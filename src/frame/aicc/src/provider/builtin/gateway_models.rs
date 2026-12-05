use super::super::{
    validate_discovery, DiscoveredModel, DiscoveryContext, ModelAvailability, ProviderDiscovery,
    ProviderDiscoverySnapshot, ProviderError, ProviderHealthState, ProviderResult,
};
use super::openai_responses_compatible::{
    ensure_openai_compatible_models_success, OpenAiCompatibleModelsTransport,
};
use crate::catalog::Pricing;
use crate::protocol::{render_client_base_url, HttpBody, HttpRequest, HttpTransport};
use async_trait::async_trait;
use buckyos_api::ApiType;
use futures_util::stream::{self, StreamExt, TryStreamExt};
use reqwest::Method;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

const LLM_API_TYPES: [ApiType; 5] = [
    ApiType::Llm,
    ApiType::VisionOcr,
    ApiType::VisionCaption,
    ApiType::VisionDetect,
    ApiType::VisionSegment,
];
const OLLAMA_SHOW_CONCURRENCY: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GatewayModels {
    /// LiteLLM proxy `GET {origin}/model/info`.
    LiteLlm,
    /// LM Studio `GET {origin}/api/v1/models`.
    LmStudio,
    /// Ollama `GET {origin}/api/tags`, then `POST {origin}/api/show` per model.
    Ollama,
}

#[derive(Clone)]
pub(crate) struct GatewayModelsDiscovery {
    kind: GatewayModels,
    transport: Arc<dyn OpenAiCompatibleModelsTransport>,
}

impl GatewayModelsDiscovery {
    pub(crate) fn new(kind: GatewayModels, transport: HttpTransport) -> Self {
        Self {
            kind,
            transport: Arc::new(transport),
        }
    }

    #[cfg(test)]
    fn with_transport(kind: GatewayModels, transport: Arc<dyn OpenAiCompatibleModelsTransport>) -> Self {
        Self { kind, transport }
    }

    async fn get_json(
        &self,
        context: &DiscoveryContext<'_>,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> ProviderResult<Value> {
        let provider = context.profile.provider_profile_id.as_str();
        let origin = render_client_base_url("{origin}", &context.instance.base_url)
            .map_err(|error| ProviderError::InvalidConfiguration(error.to_string()))?;
        let mut request = HttpRequest::new(method, format!("{origin}/{path}"));
        context
            .credential
            .apply(&mut request.headers)
            .map_err(|error| ProviderError::Credential(error.to_string()))?;
        if let Some(body) = body {
            request.body = HttpBody::Json(body);
        }
        request.timeout = Some(Duration::from_secs(30));
        request.max_response_bytes = Some(8 * 1024 * 1024);
        let limit = request.max_response_bytes.unwrap_or_default();
        let response = self
            .transport
            .send(request)
            .await
            .map_err(|error| ProviderError::Discovery(error.to_string()))?;
        ensure_openai_compatible_models_success(&response, provider)?;
        response
            .json(limit)
            .map_err(|error| ProviderError::DiscoveryResponse(error.to_string()))
    }

    async fn ollama_models(&self, context: &DiscoveryContext<'_>) -> ProviderResult<Vec<DiscoveredModel>> {
        let tags = self.get_json(context, Method::GET, "api/tags", None).await?;
        let names = tags
            .get("models")
            .and_then(Value::as_array)
            .ok_or_else(|| response_error("Ollama tags require models"))?
            .iter()
            .map(|model| {
                model
                    .get("name")
                    .or_else(|| model.get("model"))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| response_error("Ollama model requires a name"))
            })
            .collect::<ProviderResult<BTreeSet<_>>>()?;
        stream::iter(names)
            .map(|name| async move {
                let show = self
                    .get_json(context, Method::POST, "api/show", Some(json!({ "model": name })))
                    .await?;
                parse_ollama_model(&name, &show)
            })
            .buffered(OLLAMA_SHOW_CONCURRENCY)
            .try_collect()
            .await
    }
}

#[async_trait]
impl ProviderDiscovery for GatewayModelsDiscovery {
    async fn discover(
        &self,
        context: &DiscoveryContext<'_>,
    ) -> ProviderResult<ProviderDiscoverySnapshot> {
        let models = match self.kind {
            GatewayModels::LiteLlm => parse_litellm_model_info(
                &self.get_json(context, Method::GET, "model/info", None).await?,
            )?,
            GatewayModels::LmStudio => parse_lmstudio_models(
                &self.get_json(context, Method::GET, "api/v1/models", None).await?,
            )?,
            GatewayModels::Ollama => self.ollama_models(context).await?,
        };
        let snapshot = ProviderDiscoverySnapshot {
            revision: None,
            discovered_at_ms: super::super::now_ms()?,
            health: ProviderHealthState::Healthy,
            models,
        };
        validate_discovery(&snapshot)?;
        Ok(snapshot)
    }
}

fn response_error(message: &str) -> ProviderError {
    ProviderError::DiscoveryResponse(message.to_owned())
}

fn discovered(provider_model_id: &str) -> ProviderResult<DiscoveredModel> {
    if provider_model_id.trim().is_empty() || provider_model_id.contains('@') {
        return Err(ProviderError::DiscoveryResponse(format!(
            "invalid model id `{provider_model_id}`"
        )));
    }
    Ok(DiscoveredModel {
        provider_model_id: provider_model_id.to_owned(),
        match_id: None,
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
        max_context_tokens: None,
    })
}

/// One entry per `model_name`: LiteLLM balances the deployments that share
/// a name, so a price they disagree on is unknown.
fn parse_litellm_model_info(value: &Value) -> ProviderResult<Vec<DiscoveredModel>> {
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| response_error("LiteLLM model info requires data"))?;
    let mut models: BTreeMap<String, DiscoveredModel> = BTreeMap::new();
    for entry in data {
        let name = entry
            .get("model_name")
            .and_then(Value::as_str)
            .ok_or_else(|| response_error("LiteLLM model info requires model_name"))?;
        if name.contains('*') {
            continue;
        }
        let params = entry.get("litellm_params");
        let info = entry.get("model_info");
        let api_types = match info.and_then(|info| info.get("mode")).and_then(Value::as_str) {
            Some(mode) => match litellm_api_types(mode) {
                Some(api_types) => Some(api_types),
                None => continue,
            },
            None => None,
        };
        let mut model = discovered(name)?;
        model.match_id = params
            .and_then(|params| params.get("model"))
            .and_then(Value::as_str)
            .filter(|upstream| *upstream != name)
            .map(str::to_owned);
        model.api_types = api_types;
        if info
            .and_then(|info| info.get("supports_vision"))
            .and_then(Value::as_bool)
            == Some(false)
        {
            model.unsupported_features.insert("vision".into());
        }
        model.max_context_tokens = info
            .and_then(|info| info.get("max_input_tokens"))
            .and_then(Value::as_u64);
        model.pricing = litellm_configured_pricing(params, info)?;
        match models.get_mut(name) {
            Some(existing) => {
                if existing.pricing != model.pricing {
                    existing.pricing = None;
                }
            }
            None => {
                models.insert(name.to_owned(), model);
            }
        }
    }
    Ok(models.into_values().collect())
}

fn litellm_api_types(mode: &str) -> Option<Vec<ApiType>> {
    Some(match mode {
        "chat" | "responses" => LLM_API_TYPES.to_vec(),
        "embedding" => vec![ApiType::EmbeddingText],
        "image_generation" => vec![ApiType::ImageTextToImage],
        "audio_transcription" => vec![ApiType::AudioSpeechRecognition],
        "audio_speech" => vec![ApiType::AudioTextToSpeech],
        "rerank" => vec![ApiType::Rerank],
        _ => return None,
    })
}

/// Only the prices the administrator set: those in `litellm_params`, and
/// those `model_info.pricing_overrides` names. Prices LiteLLM fills in from
/// its own cost map are not the Provider's, so without either the price is
/// unknown.
fn litellm_configured_pricing(
    params: Option<&Value>,
    info: Option<&Value>,
) -> ProviderResult<Option<Pricing>> {
    let overrides = info
        .and_then(|info| info.get("pricing_overrides"))
        .and_then(Value::as_array)
        .map(|names| names.iter().filter_map(Value::as_str).collect::<BTreeSet<_>>())
        .unwrap_or_default();
    let price = |field: &str| -> ProviderResult<Option<f64>> {
        let value = params
            .and_then(|params| params.get(field))
            .filter(|value| !value.is_null())
            .or_else(|| {
                overrides
                    .contains(field)
                    .then(|| info.and_then(|info| info.get(field)))
                    .flatten()
                    .filter(|value| !value.is_null())
            });
        match value {
            None => Ok(None),
            Some(value) => value
                .as_f64()
                .filter(|value| value.is_finite() && *value >= 0.0)
                .map(Some)
                .ok_or_else(|| {
                    ProviderError::DiscoveryResponse(format!(
                        "LiteLLM {field} must be a non-negative number"
                    ))
                }),
        }
    };
    let (Some(input_token), Some(output_token)) =
        (price("input_cost_per_token")?, price("output_cost_per_token")?)
    else {
        return Ok(None);
    };
    Ok(Some(Pricing {
        currency: "USD".to_owned(),
        source_url: None,
        verified_at: None,
        ratio_exception: None,
        input_token: Some(input_token),
        output_token: Some(output_token),
        cache_input_token: price("cache_read_input_token_cost")?,
        cache_write_input_token: price("cache_creation_input_token_cost")?,
        cache_write_1h_input_token: None,
        audio_input_token: None,
        image_input_token: None,
        video_input_token: None,
        audio_output_token: None,
        image_output_token: None,
        video_output_token: None,
        estimated_cost: None,
        unit: None,
        amount: None,
        rules: Vec::new(),
        tiers: None,
        time_windows: Vec::new(),
        addons: Vec::new(),
    }))
}

/// Models not loaded yet are listed too: LM Studio loads them on demand.
fn parse_lmstudio_models(value: &Value) -> ProviderResult<Vec<DiscoveredModel>> {
    let entries = value
        .get("models")
        .and_then(Value::as_array)
        .ok_or_else(|| response_error("LM Studio models require models"))?;
    let mut models = Vec::new();
    for entry in entries {
        let api_types = match entry.get("type").and_then(Value::as_str) {
            Some("llm") => LLM_API_TYPES.to_vec(),
            Some("embedding") => vec![ApiType::EmbeddingText],
            _ => continue,
        };
        let key = entry
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| response_error("LM Studio model requires a key"))?;
        let mut model = discovered(key)?;
        model.api_types = Some(api_types);
        if entry.pointer("/capabilities/vision").and_then(Value::as_bool) == Some(false) {
            model.unsupported_features.insert("vision".into());
        }
        model.max_context_tokens = entry
            .get("max_context_length")
            .or_else(|| entry.get("context_length"))
            .and_then(Value::as_u64);
        models.push(model);
    }
    Ok(models)
}

/// Ollama writes `family:tag`; the catalog writes `family-tag`, and `latest`
/// names no size.
fn ollama_match_id(name: &str) -> Option<String> {
    let normalized = name.strip_suffix(":latest").unwrap_or(name).replace(':', "-");
    (normalized != name).then_some(normalized)
}

fn parse_ollama_model(name: &str, show: &Value) -> ProviderResult<DiscoveredModel> {
    let mut model = discovered(name)?;
    model.match_id = ollama_match_id(name);
    let capabilities = show
        .get("capabilities")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect::<BTreeSet<_>>());
    if let Some(capabilities) = capabilities {
        let mut api_types = Vec::new();
        if capabilities.contains("completion") {
            api_types.extend(LLM_API_TYPES);
            for (capability, feature) in [
                ("vision", "vision"),
                ("tools", "tool_call"),
                ("thinking", "reasoning"),
            ] {
                if !capabilities.contains(capability) {
                    model.unsupported_features.insert(feature.into());
                }
            }
        }
        if capabilities.contains("embedding") {
            api_types.push(ApiType::EmbeddingText);
        }
        model.api_types = Some(api_types);
    }
    let info = show.get("model_info");
    model.max_context_tokens = info
        .and_then(|info| info.get("general.architecture"))
        .and_then(Value::as_str)
        .and_then(|architecture| info?.get(format!("{architecture}.context_length")))
        .and_then(Value::as_u64);
    Ok(model)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{HttpResponse, ProtocolResultValue, ResolvedCredential};
    use crate::provider::{CredentialReference, ProviderInstanceConfig};
    use bytes::Bytes;
    use reqwest::header::{HeaderMap, AUTHORIZATION};
    use reqwest::StatusCode;
    use std::sync::Mutex;

    struct FakeTransport {
        responses: BTreeMap<String, Value>,
        requests: Mutex<Vec<HttpRequest>>,
    }

    impl FakeTransport {
        fn new(responses: impl IntoIterator<Item = (&'static str, Value)>) -> Arc<Self> {
            Arc::new(Self {
                responses: responses
                    .into_iter()
                    .map(|(key, value)| (key.to_owned(), value))
                    .collect(),
                requests: Mutex::new(Vec::new()),
            })
        }
    }

    #[async_trait]
    impl OpenAiCompatibleModelsTransport for FakeTransport {
        async fn send(&self, request: HttpRequest) -> ProtocolResultValue<HttpResponse> {
            let key = match &request.body {
                HttpBody::Json(body) => format!(
                    "{} {} {}",
                    request.method,
                    request.url,
                    body["model"].as_str().unwrap_or_default()
                ),
                _ => format!("{} {}", request.method, request.url),
            };
            self.requests.lock().unwrap().push(request);
            let (status, body) = match self.responses.get(&key) {
                Some(body) => (StatusCode::OK, body.clone()),
                None => (StatusCode::NOT_FOUND, json!({"error": {"message": key}})),
            };
            Ok(HttpResponse {
                status,
                headers: HeaderMap::new(),
                body: Bytes::from(serde_json::to_vec(&body).unwrap()),
                request_id: "request-1".into(),
                retry_after: None,
            })
        }
    }

    async fn discover(
        kind: GatewayModels,
        profile_id: &str,
        base_url: &str,
        credential: ResolvedCredential,
        transport: Arc<FakeTransport>,
    ) -> ProviderResult<ProviderDiscoverySnapshot> {
        let profile = super::super::builtin_profile(profile_id, crate::provider::DiscoveryMode::MachineApi);
        let instance = ProviderInstanceConfig {
            provider_instance_name: format!("{profile_id}-main"),
            provider_profile_id: profile_id.into(),
            protocol_adapter_id: profile.default_protocol_adapter_id.clone(),
            protocol_clients: Vec::new(),
            base_url: base_url.into(),
            operation_base_urls: BTreeMap::new(),
            credential: CredentialReference {
                reference: "secret://gateway".into(),
            },
            credential_kind: None,
            provider_rules_id: None,
            region: None,
            workspace: None,
            account: None,
            request_timeout: Duration::from_secs(30),
            auto_sync_models: true,
            instance_rules: None,
        };
        GatewayModelsDiscovery::with_transport(kind, transport)
            .discover(&DiscoveryContext {
                profile: &profile,
                instance: &instance,
                credential: &credential,
            })
            .await
    }

    fn by_id(snapshot: &ProviderDiscoverySnapshot) -> BTreeMap<&str, &DiscoveredModel> {
        snapshot
            .models
            .iter()
            .map(|model| (model.provider_model_id.as_str(), model))
            .collect()
    }

    fn litellm_entry(name: &str, model: &str, params: Value, info: Value) -> Value {
        let mut litellm_params = json!({"model": model, "api_base": "https://upstream.example"});
        litellm_params
            .as_object_mut()
            .unwrap()
            .extend(params.as_object().unwrap().clone());
        json!({"model_name": name, "litellm_params": litellm_params, "model_info": info})
    }

    #[tokio::test]
    async fn litellm_reads_aliases_modes_and_only_configured_prices() {
        let builtin_price = json!({
            "mode": "chat", "max_input_tokens": 200000, "supports_vision": true,
            "input_cost_per_token": 0.000003, "output_cost_per_token": 0.000015,
            "pricing_overrides": []
        });
        let transport = FakeTransport::new([(
            "GET http://litellm.lan:4000/model/info",
            json!({"data": [
                litellm_entry("my-claude", "anthropic/claude-sonnet-4-5", json!({}), builtin_price),
                litellm_entry(
                    "priced-gpt",
                    "openai/gpt-5.4",
                    json!({"input_cost_per_token": 0.000001, "output_cost_per_token": 0.000002}),
                    json!({"mode": "responses", "supports_vision": false}),
                ),
                litellm_entry(
                    "info-priced",
                    "openai/gpt-5.4-mini",
                    json!({}),
                    json!({
                        "mode": "chat",
                        "input_cost_per_token": 0.0000004, "output_cost_per_token": 0.0000016,
                        "cache_read_input_token_cost": 0.0000001,
                        "pricing_overrides": ["cache_read_input_token_cost", "input_cost_per_token", "output_cost_per_token"]
                    }),
                ),
                litellm_entry("embed", "openai/text-embedding-3-large", json!({}), json!({"mode": "embedding"})),
                litellm_entry("moderate", "openai/omni-moderation-latest", json!({}), json!({"mode": "moderation"})),
                litellm_entry("anthropic/*", "anthropic/*", json!({}), json!({})),
                litellm_entry("balanced", "openai/gpt-5.4", json!({"input_cost_per_token": 0.1, "output_cost_per_token": 0.2}), json!({"mode": "chat"})),
                litellm_entry("balanced", "azure/gpt-5.4", json!({"input_cost_per_token": 0.3, "output_cost_per_token": 0.4}), json!({"mode": "chat"})),
            ]}),
        )]);
        let snapshot = discover(
            GatewayModels::LiteLlm,
            "litellm",
            "http://litellm.lan:4000/v1",
            ResolvedCredential::bearer("secret://gateway", "sk-virtual").unwrap(),
            transport.clone(),
        )
        .await
        .unwrap();
        let requests = transport.requests.lock().unwrap();
        assert_eq!(
            requests[0].headers.get(AUTHORIZATION).unwrap(),
            "Bearer sk-virtual"
        );
        drop(requests);
        let models = by_id(&snapshot);
        assert_eq!(
            models.keys().copied().collect::<Vec<_>>(),
            ["balanced", "embed", "info-priced", "my-claude", "priced-gpt"]
        );
        let claude = models["my-claude"];
        assert_eq!(claude.match_id.as_deref(), Some("anthropic/claude-sonnet-4-5"));
        assert_eq!(claude.api_types.as_deref(), Some(&LLM_API_TYPES[..]));
        assert_eq!(claude.max_context_tokens, Some(200000));
        assert!(claude.pricing.is_none());
        let priced = models["priced-gpt"].pricing.as_ref().unwrap();
        assert_eq!(
            (priced.currency.as_str(), priced.input_token, priced.output_token),
            ("USD", Some(0.000001), Some(0.000002))
        );
        assert!(models["priced-gpt"].unsupported_features.contains("vision"));
        let info_priced = models["info-priced"].pricing.as_ref().unwrap();
        assert_eq!(info_priced.input_token, Some(0.0000004));
        assert_eq!(info_priced.cache_input_token, Some(0.0000001));
        assert_eq!(
            models["embed"].api_types.as_deref(),
            Some(&[ApiType::EmbeddingText][..])
        );
        assert!(models["balanced"].pricing.is_none());
    }

    #[tokio::test]
    async fn lmstudio_reads_types_context_and_vision_without_a_credential() {
        let transport = FakeTransport::new([(
            "GET http://127.0.0.1:1234/api/v1/models",
            json!({"models": [
                {
                    "type": "llm", "publisher": "google", "key": "google/gemma-4-26b-a4b",
                    "display_name": "Gemma 4", "architecture": "gemma4",
                    "quantization": {"name": "Q4_K_M", "bits_per_weight": 4},
                    "size_bytes": 1, "params_string": "26B", "loaded_instances": [],
                    "max_context_length": 131072, "format": "gguf",
                    "capabilities": {"vision": true, "trained_for_tool_use": true},
                    "variants": ["google/gemma-4-26b-a4b@q4_k_m"],
                    "selected_variant": "google/gemma-4-26b-a4b@q4_k_m"
                },
                {
                    "type": "llm", "publisher": "qwen", "key": "qwen/qwen3-8b",
                    "loaded_instances": [], "max_context_length": 40960,
                    "capabilities": {"vision": false, "trained_for_tool_use": true}
                },
                {
                    "type": "embedding", "publisher": "nomic-ai",
                    "key": "text-embedding-nomic-embed-text-v1.5", "loaded_instances": [],
                    "max_context_length": 2048
                },
                {"type": "decision", "key": "some-decision-model", "loaded_instances": []}
            ]}),
        )]);
        let snapshot = discover(
            GatewayModels::LmStudio,
            "lmstudio",
            "http://127.0.0.1:1234/v1",
            ResolvedCredential::none("anonymous://lmstudio-main", crate::protocol::CredentialKind::Bearer)
                .unwrap(),
            transport.clone(),
        )
        .await
        .unwrap();
        assert!(transport.requests.lock().unwrap()[0]
            .headers
            .get(AUTHORIZATION)
            .is_none());
        let models = by_id(&snapshot);
        assert_eq!(
            models.keys().copied().collect::<Vec<_>>(),
            ["google/gemma-4-26b-a4b", "qwen/qwen3-8b", "text-embedding-nomic-embed-text-v1.5"]
        );
        assert_eq!(models["google/gemma-4-26b-a4b"].max_context_tokens, Some(131072));
        assert!(models["google/gemma-4-26b-a4b"].unsupported_features.is_empty());
        assert!(models["qwen/qwen3-8b"].unsupported_features.contains("vision"));
        assert_eq!(
            models["text-embedding-nomic-embed-text-v1.5"].api_types.as_deref(),
            Some(&[ApiType::EmbeddingText][..])
        );
    }

    #[tokio::test]
    async fn ollama_reads_capabilities_context_and_normalizes_tags() {
        let transport = FakeTransport::new([
            (
                "GET http://127.0.0.1:11434/api/tags",
                json!({"models": [
                    {"name": "qwen3.8:27b", "model": "qwen3.8:27b", "size": 1, "digest": "a",
                     "details": {"format": "gguf", "family": "qwen3", "parameter_size": "27B", "quantization_level": "Q4_K_M"}},
                    {"name": "gemma4:latest", "model": "gemma4:latest", "size": 1, "digest": "b", "details": {}},
                    {"name": "nomic-embed-text:latest", "model": "nomic-embed-text:latest", "size": 1, "digest": "c", "details": {}}
                ]}),
            ),
            (
                "POST http://127.0.0.1:11434/api/show qwen3.8:27b",
                json!({
                    "capabilities": ["completion", "tools", "thinking"],
                    "model_info": {"general.architecture": "qwen3", "qwen3.context_length": 262144}
                }),
            ),
            (
                "POST http://127.0.0.1:11434/api/show gemma4:latest",
                json!({
                    "capabilities": ["completion", "thinking", "vision"],
                    "model_info": {"general.architecture": "gemma4", "gemma4.context_length": 131072}
                }),
            ),
            (
                "POST http://127.0.0.1:11434/api/show nomic-embed-text:latest",
                json!({
                    "capabilities": ["embedding"],
                    "model_info": {"general.architecture": "nomic-bert", "nomic-bert.context_length": 2048}
                }),
            ),
        ]);
        let snapshot = discover(
            GatewayModels::Ollama,
            "ollama",
            "http://127.0.0.1:11434/v1",
            ResolvedCredential::none("anonymous://ollama-main", crate::protocol::CredentialKind::Bearer)
                .unwrap(),
            transport,
        )
        .await
        .unwrap();
        let models = by_id(&snapshot);
        let qwen = models["qwen3.8:27b"];
        assert_eq!(qwen.match_id.as_deref(), Some("qwen3.8-27b"));
        assert_eq!(qwen.max_context_tokens, Some(262144));
        assert_eq!(
            qwen.unsupported_features,
            BTreeSet::from(["vision".to_owned()])
        );
        let gemma = models["gemma4:latest"];
        assert_eq!(gemma.match_id.as_deref(), Some("gemma4"));
        assert_eq!(
            gemma.unsupported_features,
            BTreeSet::from(["tool_call".to_owned()])
        );
        let embed = models["nomic-embed-text:latest"];
        assert_eq!(embed.api_types.as_deref(), Some(&[ApiType::EmbeddingText][..]));
        assert_eq!(embed.max_context_tokens, Some(2048));
    }

    #[tokio::test]
    async fn a_failed_detail_request_fails_the_discovery() {
        let transport = FakeTransport::new([(
            "GET http://127.0.0.1:11434/api/tags",
            json!({"models": [{"name": "qwen3:8b"}]}),
        )]);
        let error = discover(
            GatewayModels::Ollama,
            "ollama",
            "http://127.0.0.1:11434/v1",
            ResolvedCredential::none("anonymous://ollama-main", crate::protocol::CredentialKind::Bearer)
                .unwrap(),
            transport,
        )
        .await
        .unwrap_err();
        assert!(matches!(error, ProviderError::Discovery(_)), "{error:?}");
    }

    #[test]
    fn model_ids_with_the_instance_separator_are_rejected() {
        assert!(parse_lmstudio_models(&json!({"models": [
            {"type": "llm", "key": "google/gemma-4-26b-a4b@q4_k_m"}
        ]}))
        .is_err());
    }
}
