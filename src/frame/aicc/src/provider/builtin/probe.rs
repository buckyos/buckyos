//! `provider.probe`: what a generic endpoint serves, asked once while a
//! custom instance is added. Only free requests go out: GETs of model lists
//! and software signatures, and an empty-object POST to each client's probe
//! path, which no endpoint can turn into inference. Nothing is stored; the
//! answer is a draft client list for `provider.validate` and `provider.add`.

use super::registry::BuiltinProviderRegistry;
use crate::catalog::CatalogSnapshot;
use crate::protocol::{
    render_client_base_url, AdapterCredentialContract, AdapterDescriptor, CredentialKind, HttpBody,
    HttpRequest, HttpTransport, ResolvedCredential, CLAUDE_MESSAGES_VERSION,
};
use crate::provider::{ProviderError, ProviderResult};
use buckyos_api::{
    ProviderClientCredential, ProviderCredentialKind, ProviderProbeClient, ProviderProbeEvidence,
    ProviderProbeFamily, ProviderProbeResponse, ProviderProbeSoftware, ProviderProbeStatus,
    ProviderProtocolAdapter,
};
use futures_util::future::join_all;
use reqwest::header::{HeaderName, HeaderValue};
use reqwest::Method;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Clone, Copy, Debug)]
pub(crate) struct ProbeLimits {
    pub request_timeout: Duration,
    pub total_timeout: Duration,
}

impl Default for ProbeLimits {
    fn default() -> Self {
        Self {
            request_timeout: Duration::from_secs(5),
            total_timeout: Duration::from_secs(30),
        }
    }
}

const PROBE_RESPONSE_LIMIT: usize = 8 * 1024 * 1024;
const PROBE_CREDENTIAL_REF: &str = "provider-probe";

/// The model list of one protocol family: `GET {base_url}/models`, carrying
/// the secret as the family's own clients do.
struct FamilyListing {
    protocol_family_id: &'static str,
    base_url: &'static str,
    headers: &'static [(&'static str, &'static str)],
}

const FAMILY_LISTINGS: [FamilyListing; 3] = [
    FamilyListing {
        protocol_family_id: "openai",
        base_url: "{base}",
        headers: &[],
    },
    FamilyListing {
        protocol_family_id: "claude",
        base_url: "{origin}/v1",
        headers: &[("anthropic-version", CLAUDE_MESSAGES_VERSION)],
    },
    FamilyListing {
        protocol_family_id: "gemini",
        base_url: "{origin}/v1beta",
        headers: &[],
    },
];

/// Which client is the default when several answer: the ecosystem-style
/// OpenAI Chat first (protocol client TODO Q12), then by family. Clients not
/// named here follow in registry order.
const DEFAULT_CLIENT_PREFERENCE: [&str; 6] = [
    "legacy-openai-chat-completions",
    "openai-chat-completions",
    "openai-responses",
    "legacy-claude-messages",
    "claude-messages",
    "gemini-generate-content",
];

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Presentation {
    Bearer,
    Header(String),
}

impl Presentation {
    fn of(contract: &AdapterCredentialContract) -> Self {
        match (&contract.kind, &contract.header_name) {
            (CredentialKind::NamedHeader, Some(name)) => Self::Header(name.clone()),
            _ => Self::Bearer,
        }
    }

    fn client_credential(&self) -> ProviderClientCredential {
        match self {
            Self::Bearer => ProviderClientCredential {
                kind: ProviderCredentialKind::Bearer,
                header_name: None,
            },
            Self::Header(name) => ProviderClientCredential {
                kind: ProviderCredentialKind::NamedHeader,
                header_name: Some(name.clone()),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ProbeRequest {
    method: &'static str,
    url: String,
    presentation: Presentation,
    headers: Vec<(&'static str, &'static str)>,
}

#[derive(Clone, Debug)]
struct Outcome {
    http_status: Option<u16>,
    body: Option<Value>,
    error: Option<String>,
}

#[derive(Clone, Debug)]
struct Answer {
    request: ProbeRequest,
    outcome: Outcome,
}

impl Answer {
    fn evidence(&self) -> ProviderProbeEvidence {
        ProviderProbeEvidence {
            method: self.request.method.to_owned(),
            url: self.request.url.clone(),
            http_status: self.outcome.http_status,
            error: self.outcome.error.clone(),
        }
    }
}

fn interface_status(outcome: &Outcome) -> ProviderProbeStatus {
    match outcome.http_status {
        Some(200..=299 | 400 | 415 | 422) => ProviderProbeStatus::Present,
        Some(401 | 403) => ProviderProbeStatus::Unauthorized,
        Some(404 | 405) => ProviderProbeStatus::Absent,
        _ => ProviderProbeStatus::Unknown,
    }
}

fn listed_models(body: &Value) -> Option<Vec<String>> {
    if let Some(data) = body.get("data").and_then(Value::as_array) {
        return Some(
            data.iter()
                .filter_map(|model| model.get("id").and_then(Value::as_str))
                .map(str::to_owned)
                .collect(),
        );
    }
    body.get("models").and_then(Value::as_array).map(|models| {
        models
            .iter()
            .filter_map(|model| model.get("name").or_else(|| model.get("id")))
            .filter_map(Value::as_str)
            .map(|name| name.strip_prefix("models/").unwrap_or(name).to_owned())
            .collect()
    })
}

fn list_status(outcome: &Outcome) -> ProviderProbeStatus {
    match outcome.http_status {
        Some(200..=299) if outcome.body.as_ref().and_then(listed_models).is_some() => {
            ProviderProbeStatus::Present
        }
        Some(200..=299 | 404 | 405) => ProviderProbeStatus::Absent,
        Some(401 | 403) => ProviderProbeStatus::Unauthorized,
        _ => ProviderProbeStatus::Unknown,
    }
}

fn is_refusal(outcome: &Outcome) -> bool {
    matches!(outcome.http_status, Some(401 | 403))
}

struct Prober<'a> {
    transport: &'a HttpTransport,
    secret: Option<&'a str>,
    limits: ProbeLimits,
    answers: BTreeMap<ProbeRequest, Outcome>,
}

impl Prober<'_> {
    /// Sends every request not answered yet, concurrently.
    async fn ask(&mut self, requests: impl IntoIterator<Item = ProbeRequest>) {
        let mut pending = requests
            .into_iter()
            .filter(|request| !self.answers.contains_key(request))
            .collect::<Vec<_>>();
        pending.sort();
        pending.dedup();
        let outcomes = join_all(pending.iter().map(|request| self.send(request))).await;
        self.answers.extend(pending.into_iter().zip(outcomes));
    }

    fn answer(&self, request: &ProbeRequest) -> Answer {
        Answer {
            request: request.clone(),
            outcome: self.answers[request].clone(),
        }
    }

    /// Without a secret every request goes out bare, so it is asked once.
    fn presentation(&self, presentation: Presentation) -> Presentation {
        if self.secret.is_some() {
            presentation
        } else {
            Presentation::Bearer
        }
    }

    async fn send(&self, request: &ProbeRequest) -> Outcome {
        let method = if request.method == "POST" {
            Method::POST
        } else {
            Method::GET
        };
        let mut http = HttpRequest::new(method, request.url.clone());
        http.timeout = Some(self.limits.request_timeout);
        http.max_response_bytes = Some(PROBE_RESPONSE_LIMIT);
        if request.method == "POST" {
            http.body = HttpBody::Json(json!({}));
        }
        for (name, value) in &request.headers {
            http.headers.insert(
                HeaderName::from_static(name),
                HeaderValue::from_static(value),
            );
        }
        if let Some(secret) = self.secret {
            let credential = match &request.presentation {
                Presentation::Bearer => ResolvedCredential::bearer(PROBE_CREDENTIAL_REF, secret),
                Presentation::Header(name) => {
                    ResolvedCredential::named_header(PROBE_CREDENTIAL_REF, name, secret)
                }
            };
            if let Err(error) = credential.and_then(|credential| credential.apply(&mut http.headers)) {
                return Outcome {
                    http_status: None,
                    body: None,
                    error: Some(error.message),
                };
            }
        }
        match self.transport.send(http).await {
            Ok(response) => Outcome {
                http_status: Some(response.status.as_u16()),
                body: serde_json::from_slice(&response.body).ok(),
                error: None,
            },
            Err(error) => Outcome {
                http_status: None,
                body: None,
                error: Some(error.message),
            },
        }
    }

    /// The answer with the contract's credential, or with a Bearer token when
    /// the contract's header is refused and the token is not.
    async fn ask_with_fallback(&mut self, requests: Vec<ProbeRequest>) -> Vec<Answer> {
        self.ask(requests.clone()).await;
        let retries = requests
            .iter()
            .filter(|request| {
                self.secret.is_some()
                    && request.presentation != Presentation::Bearer
                    && is_refusal(&self.answers[*request])
            })
            .map(|request| ProbeRequest {
                presentation: Presentation::Bearer,
                ..request.clone()
            })
            .collect::<Vec<_>>();
        self.ask(retries).await;
        requests
            .iter()
            .map(|request| {
                let retry = ProbeRequest {
                    presentation: Presentation::Bearer,
                    ..request.clone()
                };
                match self.answers.get(&retry) {
                    Some(outcome) if is_refusal(&self.answers[request]) && !is_refusal(outcome) => {
                        self.answer(&retry)
                    }
                    _ => self.answer(request),
                }
            })
            .collect()
    }
}

struct Candidate {
    base_url: String,
    recognized: Vec<ProviderProbeSoftware>,
    families: Vec<ProviderProbeFamily>,
    clients: Vec<ProviderProbeClient>,
}

impl Candidate {
    fn answered(&self) -> usize {
        self.clients
            .iter()
            .filter(|client| {
                matches!(
                    client.status,
                    ProviderProbeStatus::Present | ProviderProbeStatus::Unauthorized
                )
            })
            .count()
    }
}

fn base_candidates(base_url: &str) -> ProviderResult<Vec<String>> {
    let url = reqwest::Url::parse(base_url)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https") && url.has_host())
        .ok_or_else(|| {
            ProviderError::InvalidConfiguration("probe base URL must be an http(s) URL".into())
        })?;
    let base = base_url.trim_end_matches('/').to_owned();
    let mut candidates = vec![base];
    if matches!(url.path(), "" | "/") {
        candidates.push(format!("{}/v1", url.origin().ascii_serialization()));
    }
    Ok(candidates)
}

fn render(template: &str, base_url: &str) -> ProviderResult<String> {
    render_client_base_url(template, base_url)
        .map_err(|error| ProviderError::InvalidConfiguration(error.to_string()))
}

fn family_contract<'a>(
    adapters: &[&'a AdapterDescriptor],
    protocol_family_id: &str,
) -> Option<&'a AdapterCredentialContract> {
    adapters
        .iter()
        .find(|adapter| {
            adapter.protocol_family_id == protocol_family_id && adapter.base_adapter_id.is_none()
        })
        .map(|adapter| &adapter.credential)
}

/// How an answering interface took the secret, when not as `contract` says.
fn changed_credential(
    answer: &Answer,
    status: ProviderProbeStatus,
    contract: &AdapterCredentialContract,
    secret: Option<&str>,
) -> Option<ProviderClientCredential> {
    (status == ProviderProbeStatus::Present
        && secret.is_some()
        && answer.request.presentation != Presentation::of(contract))
        .then(|| answer.request.presentation.client_credential())
}

fn preference_rank(adapter: &AdapterDescriptor) -> usize {
    DEFAULT_CLIENT_PREFERENCE
        .iter()
        .position(|id| *id == adapter.protocol_adapter_id)
        .unwrap_or(DEFAULT_CLIENT_PREFERENCE.len())
}

impl BuiltinProviderRegistry {
    pub(crate) async fn probe(
        &self,
        catalog: &CatalogSnapshot,
        base_url: &str,
        secret: Option<&str>,
        limits: ProbeLimits,
    ) -> ProviderResult<ProviderProbeResponse> {
        let transport = self.probe_transport()?;
        let codecs = self.codecs();
        let mut adapters = codecs
            .adapters()
            .filter(|adapter| adapter.custom_provider_selectable)
            .collect::<Vec<_>>();
        adapters.sort_by_key(|adapter| preference_rank(adapter));
        let mut prober = Prober {
            transport: &transport,
            secret: secret.filter(|secret| !secret.is_empty()),
            limits,
            answers: BTreeMap::new(),
        };
        let probe = async {
            let mut best: Option<Candidate> = None;
            for base in base_candidates(base_url)? {
                let candidate = probe_base(&mut prober, catalog, &adapters, &base).await?;
                if best
                    .as_ref()
                    .is_none_or(|best| candidate.answered() > best.answered())
                {
                    best = Some(candidate);
                }
            }
            Ok::<_, ProviderError>(best.expect("a base URL yields at least one candidate"))
        };
        let candidate = tokio::time::timeout(limits.total_timeout, probe)
            .await
            .map_err(|_| {
                ProviderError::Discovery(format!(
                    "the probe did not finish within {:?}; list the protocol clients in advanced mode",
                    limits.total_timeout
                ))
            })??;
        Ok(draft(candidate, &adapters))
    }
}

async fn probe_base(
    prober: &mut Prober<'_>,
    catalog: &CatalogSnapshot,
    adapters: &[&AdapterDescriptor],
    base: &str,
) -> ProviderResult<Candidate> {
    let mut signatures = Vec::new();
    for provider in catalog.known_providers() {
        if let Some(signature) = &provider.software_signature {
            signatures.push((
                provider,
                signature,
                ProbeRequest {
                    method: "GET",
                    url: render(&signature.url, base)?,
                    presentation: Presentation::Bearer,
                    headers: Vec::new(),
                },
            ));
        }
    }
    let mut listings = Vec::new();
    for listing in &FAMILY_LISTINGS {
        let Some(contract) = family_contract(adapters, listing.protocol_family_id) else {
            continue;
        };
        listings.push((
            listing,
            contract,
            ProbeRequest {
                method: "GET",
                url: format!("{}/models", render(listing.base_url, base)?),
                presentation: prober.presentation(Presentation::of(contract)),
                headers: listing.headers.to_vec(),
            },
        ));
    }
    prober
        .ask(signatures.iter().map(|(_, _, request)| request.clone()))
        .await;
    let listing_answers = prober
        .ask_with_fallback(listings.iter().map(|(_, _, request)| request.clone()).collect())
        .await;

    let recognized = signatures
        .iter()
        .filter_map(|(provider, signature, request)| {
            let answer = prober.answer(request);
            let matched = matches!(answer.outcome.http_status, Some(200..=299))
                && answer
                    .outcome
                    .body
                    .as_ref()
                    .is_some_and(|body| body.pointer(&signature.json_pointer).is_some());
            matched.then(|| ProviderProbeSoftware {
                provider_profile_id: provider.provider_profile_id.clone(),
                display_name: provider.display_name.clone(),
                evidence: answer.evidence(),
            })
        })
        .collect::<Vec<_>>();

    let mut families = Vec::new();
    let mut family_presentation = BTreeMap::new();
    let mut family_answers = BTreeMap::new();
    for ((listing, contract, _), answer) in listings.iter().zip(listing_answers) {
        let status = list_status(&answer.outcome);
        if status == ProviderProbeStatus::Present {
            family_presentation.insert(listing.protocol_family_id, answer.request.presentation.clone());
        }
        families.push(ProviderProbeFamily {
            protocol_family_id: listing.protocol_family_id.to_owned(),
            status,
            evidence: answer.evidence(),
            credential: changed_credential(&answer, status, contract, prober.secret),
            models: answer
                .outcome
                .body
                .as_ref()
                .filter(|_| status == ProviderProbeStatus::Present)
                .and_then(listed_models)
                .unwrap_or_default(),
        });
        family_answers.insert(listing.protocol_family_id, (listing, answer, status));
    }

    let mut probed = Vec::new();
    for adapter in adapters {
        if let Some(probe) = &adapter.probe {
            let presentation = family_presentation
                .get(adapter.protocol_family_id.as_str())
                .cloned()
                .unwrap_or_else(|| prober.presentation(Presentation::of(&adapter.credential)));
            probed.push((
                *adapter,
                &probe.base_url,
                ProbeRequest {
                    method: "POST",
                    url: format!("{}/{}", render(&probe.base_url, base)?, probe.path),
                    presentation,
                    headers: Vec::new(),
                },
            ));
        }
    }
    let probe_answers = prober
        .ask_with_fallback(probed.iter().map(|(_, _, request)| request.clone()).collect())
        .await;
    let mut answered = probed
        .iter()
        .zip(probe_answers)
        .map(|((adapter, base_url, _), answer)| {
            let status = interface_status(&answer.outcome);
            (adapter.protocol_adapter_id.as_str(), (base_url.as_str(), answer, status))
        })
        .collect::<BTreeMap<_, _>>();

    let mut clients = Vec::new();
    for adapter in adapters {
        let (base_url, answer, status) = match answered.remove(adapter.protocol_adapter_id.as_str()) {
            Some(probed) => probed,
            None => match family_answers.get(adapter.protocol_family_id.as_str()) {
                Some((listing, answer, status)) => (listing.base_url, answer.clone(), *status),
                None => continue,
            },
        };
        clients.push(ProviderProbeClient {
            protocol_adapter_id: adapter.protocol_adapter_id.clone(),
            protocol_family_id: adapter.protocol_family_id.clone(),
            status,
            needs_confirmation: matches!(
                status,
                ProviderProbeStatus::Unknown | ProviderProbeStatus::Unauthorized
            ),
            selected: false,
            base_url: (base_url != adapter.default_base_url).then(|| base_url.to_owned()),
            credential: changed_credential(&answer, status, &adapter.credential, prober.secret),
            evidence: answer.evidence(),
        });
    }
    Ok(Candidate {
        base_url: base.to_owned(),
        recognized,
        families,
        clients,
    })
}

/// Selects every present client, except an official client whose
/// ecosystem-style derivative is present too: the derivative accepts what
/// generic endpoints send. Unknown answers and refused credentials stay
/// unselected and wait for the user.
fn draft(mut candidate: Candidate, adapters: &[&AdapterDescriptor]) -> ProviderProbeResponse {
    let present = |id: &str| {
        candidate.clients.iter().any(|client| {
            client.protocol_adapter_id == id && client.status == ProviderProbeStatus::Present
        })
    };
    let superseded = adapters
        .iter()
        .filter(|adapter| present(&adapter.protocol_adapter_id))
        .filter_map(|adapter| adapter.base_adapter_id.clone())
        .collect::<Vec<_>>();
    for client in &mut candidate.clients {
        client.selected = client.status == ProviderProbeStatus::Present
            && !superseded.contains(&client.protocol_adapter_id);
    }
    let protocol_adapters = candidate
        .clients
        .iter()
        .filter(|client| client.selected)
        .map(|client| ProviderProtocolAdapter {
            id: client.protocol_adapter_id.clone(),
            base_url: client.base_url.clone(),
            credential: client.credential.clone(),
        })
        .collect();
    ProviderProbeResponse {
        base_url: candidate.base_url,
        needs_confirmation: candidate
            .clients
            .iter()
            .any(|client| client.needs_confirmation),
        recognized: candidate.recognized,
        families: candidate.families,
        clients: candidate.clients,
        protocol_adapters,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{load_builtin_metadata, MetadataSources};
    use axum::http::{HeaderMap, Method as HttpMethod, StatusCode, Uri};
    use std::sync::Arc;

    /// An endpoint that answers the listed routes, 404 elsewhere. With a
    /// key it refuses, before routing, any request without that Bearer token.
    #[derive(Clone, Default)]
    struct Endpoint {
        routes: BTreeMap<(&'static str, &'static str), (u16, Value)>,
        key: Option<&'static str>,
        delay: Duration,
    }

    impl Endpoint {
        fn route(mut self, method: &'static str, path: &'static str, status: u16, body: Value) -> Self {
            self.routes.insert((method, path), (status, body));
            self
        }

        fn models(self) -> Self {
            self.route("GET", "/v1/models", 200, json!({"object": "list", "data": [{"id": "qwen3-8b", "object": "model"}]}))
        }

        async fn serve(self) -> String {
            let endpoint = Arc::new(self);
            let app = axum::Router::new().fallback(
                move |method: HttpMethod, uri: Uri, headers: HeaderMap| {
                    let endpoint = endpoint.clone();
                    async move {
                        tokio::time::sleep(endpoint.delay).await;
                        if let Some(key) = endpoint.key {
                            let bearer = format!("Bearer {key}");
                            if headers.get("authorization").and_then(|value| value.to_str().ok())
                                != Some(bearer.as_str())
                            {
                                return (StatusCode::UNAUTHORIZED, axum::Json(json!({"error": "unauthorized"})));
                            }
                        }
                        match endpoint.routes.get(&(method.as_str(), uri.path())) {
                            Some((status, body)) => {
                                (StatusCode::from_u16(*status).unwrap(), axum::Json(body.clone()))
                            }
                            None => (StatusCode::NOT_FOUND, axum::Json(json!({"error": "not found"}))),
                        }
                    }
                },
            );
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let origin = format!("http://{}", listener.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            origin
        }
    }

    fn catalog() -> Arc<CatalogSnapshot> {
        MetadataSources {
            builtin: load_builtin_metadata().unwrap(),
            ..MetadataSources::default()
        }
        .build_snapshot(
            crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
            &crate::catalog::CatalogBuildOptions::default(),
        )
        .unwrap()
    }

    async fn probe(base_url: &str, secret: Option<&str>, limits: ProbeLimits) -> ProviderResult<ProviderProbeResponse> {
        let catalog = catalog();
        let registry = super::super::builtin_provider_registry(catalog.as_ref()).unwrap();
        registry.probe(catalog.as_ref(), base_url, secret, limits).await
    }

    fn quick() -> ProbeLimits {
        ProbeLimits {
            request_timeout: Duration::from_secs(5),
            total_timeout: Duration::from_secs(20),
        }
    }

    fn client<'a>(response: &'a ProviderProbeResponse, id: &str) -> &'a ProviderProbeClient {
        response
            .clients
            .iter()
            .find(|client| client.protocol_adapter_id == id)
            .unwrap_or_else(|| panic!("no probe result for `{id}`"))
    }

    fn family<'a>(response: &'a ProviderProbeResponse, id: &str) -> &'a ProviderProbeFamily {
        response
            .families
            .iter()
            .find(|family| family.protocol_family_id == id)
            .unwrap()
    }

    fn ids(response: &ProviderProbeResponse) -> Vec<&str> {
        response.protocol_adapters.iter().map(|adapter| adapter.id.as_str()).collect()
    }

    #[tokio::test]
    async fn an_endpoint_with_only_chat_gets_the_ecosystem_chat_client() {
        let origin = Endpoint::default()
            .models()
            .route("POST", "/v1/chat/completions", 400, json!({"error": "messages is required"}))
            .route("GET", "/api/version", 200, json!({"version": "0.12.0"}))
            .serve()
            .await;
        let response = probe(&origin, None, quick()).await.unwrap();

        assert_eq!(response.base_url, format!("{origin}/v1"));
        assert_eq!(ids(&response), ["legacy-openai-chat-completions"]);
        assert_eq!(response.protocol_adapters[0], ProviderProtocolAdapter::new("legacy-openai-chat-completions"));
        let official = client(&response, "openai-chat-completions");
        assert_eq!(official.status, ProviderProbeStatus::Present);
        assert!(!official.selected);
        let chat = client(&response, "legacy-openai-chat-completions");
        assert_eq!(chat.evidence.method, "POST");
        assert_eq!(chat.evidence.url, format!("{origin}/v1/chat/completions"));
        assert_eq!(chat.evidence.http_status, Some(400));
        assert_eq!(client(&response, "openai-responses").status, ProviderProbeStatus::Absent);
        assert_eq!(client(&response, "legacy-claude-messages").status, ProviderProbeStatus::Absent);
        assert_eq!(client(&response, "gemini-generate-content").status, ProviderProbeStatus::Absent);
        assert_eq!(family(&response, "openai").status, ProviderProbeStatus::Present);
        assert_eq!(family(&response, "openai").models, ["qwen3-8b"]);
        assert!(!response.needs_confirmation);
        assert_eq!(
            response
                .recognized
                .iter()
                .map(|software| software.provider_profile_id.as_str())
                .collect::<Vec<_>>(),
            ["ollama"]
        );
    }

    #[tokio::test]
    async fn an_endpoint_with_only_responses_gets_the_responses_client() {
        let origin = Endpoint::default()
            .models()
            .route("POST", "/v1/responses", 400, json!({"error": "input is required"}))
            .serve()
            .await;
        let response = probe(&format!("{origin}/v1/"), None, quick()).await.unwrap();

        assert_eq!(response.base_url, format!("{origin}/v1"));
        assert_eq!(ids(&response), ["openai-responses"]);
        assert_eq!(client(&response, "legacy-openai-chat-completions").status, ProviderProbeStatus::Absent);
        assert!(response.recognized.is_empty());
    }

    #[tokio::test]
    async fn an_openai_and_claude_gateway_gets_both_families_with_the_accepted_credential() {
        let origin = Endpoint {
            key: Some("sk-gateway"),
            ..Endpoint::default()
        }
        .models()
        .route("POST", "/v1/chat/completions", 422, json!({"error": "invalid"}))
        .route("POST", "/v1/messages", 400, json!({"type": "error"}))
        .route("POST", "/v1/embeddings", 400, json!({"error": "input is required"}))
        .serve()
        .await;
        let response = probe(&format!("{origin}/v1"), Some("sk-gateway"), quick()).await.unwrap();

        assert_eq!(
            ids(&response),
            ["legacy-openai-chat-completions", "legacy-claude-messages", "openai-embeddings"]
        );
        let bearer = ProviderClientCredential {
            kind: ProviderCredentialKind::Bearer,
            header_name: None,
        };
        assert_eq!(
            response.protocol_adapters[1],
            ProviderProtocolAdapter {
                id: "legacy-claude-messages".to_owned(),
                base_url: Some("{origin}".to_owned()),
                credential: Some(bearer.clone()),
            }
        );
        assert_eq!(response.protocol_adapters[0], ProviderProtocolAdapter::new("legacy-openai-chat-completions"));
        let claude = family(&response, "claude");
        assert_eq!(claude.status, ProviderProbeStatus::Present);
        assert_eq!(claude.credential, Some(bearer));
        assert!(family(&response, "openai").credential.is_none());
        assert!(!client(&response, "claude-messages").selected);
        assert_eq!(client(&response, "gemini-generate-content").status, ProviderProbeStatus::Absent);
        assert!(!response.needs_confirmation);
    }

    #[tokio::test]
    async fn a_refused_key_selects_nothing_and_asks_the_user() {
        let origin = Endpoint {
            key: Some("sk-right"),
            ..Endpoint::default()
        }
        .models()
        .route("POST", "/v1/chat/completions", 400, json!({}))
        .serve()
        .await;
        let response = probe(&format!("{origin}/v1"), Some("sk-wrong"), quick()).await.unwrap();

        assert!(response.protocol_adapters.is_empty());
        assert!(response.needs_confirmation);
        for client in &response.clients {
            assert_eq!(client.status, ProviderProbeStatus::Unauthorized, "{}", client.protocol_adapter_id);
            assert!(client.needs_confirmation && !client.selected);
            assert_eq!(client.evidence.http_status, Some(401));
        }
        assert!(response
            .families
            .iter()
            .all(|family| family.status == ProviderProbeStatus::Unauthorized && family.models.is_empty()));
    }

    #[tokio::test]
    async fn an_endpoint_that_never_answers_leaves_every_client_unknown() {
        let origin = Endpoint {
            delay: Duration::from_secs(3),
            ..Endpoint::default()
        }
        .models()
        .route("POST", "/v1/chat/completions", 400, json!({}))
        .serve()
        .await;
        let base_url = format!("{origin}/v1");
        let response = probe(
            &base_url,
            None,
            ProbeLimits {
                request_timeout: Duration::from_millis(200),
                total_timeout: Duration::from_secs(10),
            },
        )
        .await
        .unwrap();

        assert!(response.protocol_adapters.is_empty());
        assert!(response.needs_confirmation);
        assert!(!response.clients.is_empty());
        for client in &response.clients {
            assert_eq!(client.status, ProviderProbeStatus::Unknown);
            assert!(client.needs_confirmation && !client.selected);
            assert!(client.evidence.http_status.is_none());
            assert!(client.evidence.error.as_deref().is_some_and(|error| error.contains("timed out")));
        }

        let error = probe(
            &base_url,
            None,
            ProbeLimits {
                request_timeout: Duration::from_secs(5),
                total_timeout: Duration::from_millis(300),
            },
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("advanced mode"), "{error}");
    }

    #[tokio::test]
    async fn a_base_url_that_is_not_http_is_rejected() {
        let error = probe("ftp://127.0.0.1/v1", None, quick()).await.unwrap_err();
        assert!(matches!(error, ProviderError::InvalidConfiguration(_)), "{error}");
    }
}
