pub(crate) mod policy;
pub(crate) mod usecase;

use crate::canonical::{resolve_canonical_field, CanonicalMatchQuality};
use crate::error::{ModelRegistryError, RoutingError};
use crate::model::logical_item_source_name;
use crate::model::{
    AdmissionRecord, ExactModelName, ExpansionState, ExpansionStep, ModelRegistry,
    RegisteredModel, RegistryCandidate,
};
use buckyos_api::{
    features, AiccSchedulerProfile, AiccSchedulerProfileConfig, AiccSchedulerProfileWeights,
    ApiType, Capability, Feature, ModelDisable, ModelRequirement, Money, OnUnavailable,
    RouteFallback,
};
pub(crate) use policy::{
    policy_engine_for_route, CallerIdentity, PolicyEngine, QuotaLookup, QuotaSnapshot,
    QuotaSourceFactory, QuotaTruthPort,
};
#[cfg(test)]
use policy::{resolve_effective_routing_policy, scheduler_profile_for_route_profile};
use policy::{
    CandidatePolicyInput, CredentialScope, LocalityPreference, PolicyReason, ProviderPrivacy,
    ProviderTrustView, ProviderType, QuotaSource, RequestPolicyInput,
};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt;

const EPSILON: f64 = 1e-12;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RouteModelKind {
    Exact,
    Logical,
}

#[derive(Clone, Debug)]
pub(crate) struct CandidateRuntimeState {
    pub enabled: bool,
    pub credential_available: bool,
    pub provider_privacy: ProviderPrivacy,
    pub trust: Option<ProviderTrustView>,
    pub credential_scope: CredentialScope,
    pub estimated_cost: Option<Money>,
    pub p95_latency_ms: Option<f64>,
    pub cache_hit_probability: Option<f64>,
}

impl CandidateRuntimeState {
    fn is_local(&self) -> bool {
        self.trust
            .as_ref()
            .is_some_and(|trust| trust.provider_type == ProviderType::LocalInference)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct RoutingRequest {
    pub trace_id: String,
    pub request_id: String,
    pub model: String,
    pub api_type: ApiType,
    pub method: String,
    pub capability: Capability,
    pub requirements: ModelRequirement,
    pub disable: ModelDisable,
    pub allow_experimental: bool,
    pub request_units: u64,
    pub estimated_input_tokens: Option<u64>,
    pub estimated_output_tokens: Option<u64>,
    /// Measured clip lengths of a video request's references.
    pub video_clips: crate::video::ClipSummary,
    pub caller: CallerIdentity,
    /// Provider instances treated as disabled while a "when unavailable"
    /// policy looks for another model.
    pub excluded_providers: BTreeSet<String>,
    /// Exact models a `not_pricier` search already found pricier.
    pub excluded_models: BTreeSet<String>,
}

impl RoutingRequest {
    pub(crate) fn new(
        trace_id: impl Into<String>,
        request_id: impl Into<String>,
        model: impl Into<String>,
        api_type: ApiType,
        caller: CallerIdentity,
    ) -> Self {
        Self {
            trace_id: trace_id.into(),
            request_id: request_id.into(),
            model: model.into(),
            api_type,
            method: api_type.typed_method().to_owned(),
            capability: api_type.capability(),
            requirements: ModelRequirement::default(),
            disable: ModelDisable::default(),
            allow_experimental: false,
            request_units: 1,
            estimated_input_tokens: None,
            estimated_output_tokens: None,
            video_clips: Default::default(),
            caller,
            excluded_providers: BTreeSet::new(),
            excluded_models: BTreeSet::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SelectedRoute {
    pub exact_model: String,
    pub model_uid: String,
    pub provider_instance_name: String,
    pub provider_profile_id: String,
    pub protocol_adapter_id: String,
    pub model_driver_id: String,
    pub origin_model_id: String,
    pub provider_model_id: String,
    pub operation: String,
    pub inventory_revision: String,
    pub enabled_capabilities: Vec<Feature>,
    pub disabled_capabilities: Vec<Feature>,
    /// The selected model's input ceilings (`media_fit::limit_keys`), after
    /// the Provider's `capability_limits`.
    pub input_limits: BTreeMap<String, u64>,
    /// `<kind>.mime_types` of the selected model, by kind.
    pub input_mime_types: BTreeMap<String, Vec<String>>,
    pub estimated_cost: Option<Money>,
    pub final_score: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RouteDecision {
    pub selected: SelectedRoute,
    pub trace: RoutingTrace,
}

/// How the usecase table decided a route (design/aicc/aicc_router.md §11).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct UsecaseTrace {
    pub usecase: String,
    /// `default`, `zone`, `user`, `group:<id>`.
    pub usecase_source: String,
    pub on_unavailable: OnUnavailable,
    pub on_unavailable_source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_group: Option<String>,
    /// A `route_group` the caller does not own; it was ignored.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub route_group_ignored: bool,
    /// Layers whose model could not be used, and why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped_models: Vec<FallbackTraceStep>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct RoutingTrace {
    pub trace_id: String,
    pub request_id: String,
    pub api_type: String,
    pub requested_model: String,
    pub requested_model_type: RouteModelKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_logical_path: Option<String>,
    pub selected_exact_model: String,
    pub selected_provider_instance_name: String,
    pub candidate_count_before_filter: usize,
    pub candidate_count_after_filter: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub filtered_candidates: Vec<FilteredCandidateTrace>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ranked_candidates: Vec<RankedCandidateTrace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usecase: Option<UsecaseTrace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<RouteFallback>,
    pub scheduler_profile: String,
    pub score_breakdown: ScoreBreakdown,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimated_cost: Option<Money>,
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub logical_item_sources: Vec<LogicalItemSourceTrace>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub logical_admission: Vec<LogicalAdmissionTrace>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub logical_expansion: Vec<LogicalExpansionTrace>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub disabled_capabilities: Vec<Feature>,
    pub user_summary: UserFacingRouteSummary,
}

impl RoutingTrace {
    /// Drop every exact model the viewer may not see (PRD §3.4: traces must
    /// not disclose hidden candidates). Logical paths are kept.
    pub(crate) fn retain_models(&mut self, allowed: &dyn Fn(&str) -> bool) {
        let keep = |name: &str| !name.contains('@') || allowed(name);
        self.filtered_candidates
            .retain(|candidate| keep(&candidate.exact_model));
        self.ranked_candidates
            .retain(|candidate| keep(&candidate.exact_model));
        if let Some(usecase) = &mut self.usecase {
            usecase.skipped_models.retain(|step| keep(&step.from));
        }
        self.logical_item_sources
            .retain(|source| keep(&source.exact_model));
        self.logical_admission
            .retain(|admission| keep(&admission.exact_model));
        for expansion in &mut self.logical_expansion {
            expansion.items.retain(|item| keep(&item.target));
        }
        self.candidate_count_before_filter =
            self.candidate_count_after_filter + self.filtered_candidates.len();
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct FilteredCandidateTrace {
    pub exact_model: String,
    pub provider_instance_name: String,
    pub reasons: Vec<FilterReasonTrace>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct FilterReasonTrace {
    pub code: String,
    pub summary: String,
    #[serde(skip)]
    pub context: Option<ContextShortfall>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct ContextShortfall {
    pub required_context_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available_context_tokens: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct RankedCandidateTrace {
    pub exact_model: String,
    pub provider_instance_name: String,
    pub default_order: usize,
    pub item_weights: Vec<f64>,
    pub exact_model_weight: f64,
    pub provider_weight: f64,
    pub score_inputs: ScoreInputs,
    pub final_score: f64,
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct ScoreInputs {
    pub quality: f64,
    pub preference: f64,
    pub cache: f64,
    pub local: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct ScoreBreakdown {
    pub quality: f64,
    pub preference: f64,
    pub cache: f64,
    pub local: f64,
    pub final_score: f64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct FallbackTraceStep {
    pub from: String,
    pub to: String,
    pub reason: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct LogicalItemSourceTrace {
    pub exact_model: String,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct LogicalExpansionTrace {
    pub logical_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_weight: Option<f64>,
    pub items: Vec<LogicalExpansionItemTrace>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct LogicalExpansionItemTrace {
    pub name: String,
    pub target: String,
    pub weight: f64,
    pub weight_source: String,
    pub state: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct LogicalAdmissionTrace {
    pub logical_path: String,
    pub exact_model: String,
    pub provider_model_id: String,
    pub admitted: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub missing_requirements: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct UserFacingRouteSummary {
    pub display_name: String,
    pub model_family: String,
    pub provider_origin: String,
    pub reason_short: String,
    pub was_fallback: bool,
    pub was_failover: bool,
}

impl fmt::Display for RoutingError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRequest(reason) => write!(formatter, "invalid route request: {reason}"),
            Self::InvalidExactModel(model) => write!(formatter, "exact model not found: {model}"),
            Self::ExactModelUnavailable {
                exact_model,
                reasons,
            } => {
                write!(
                    formatter,
                    "exact model unavailable: {exact_model}{}",
                    format_filter_reasons(reasons)
                )
            }
            Self::NoCandidate { model, filtered } => {
                write!(
                    formatter,
                    "no candidate for {model}{}",
                    if filtered.is_empty() {
                        "; no executable route: check model identity, channel presets and task/specification admission".to_owned()
                    } else {
                        format_filtered_candidates(filtered)
                    }
                )
            }
            Self::Registry(error) => error.fmt(formatter),
        }
    }
}

fn format_filter_reasons(reasons: &[FilterReasonTrace]) -> String {
    if reasons.is_empty() {
        return String::new();
    }
    let joined = reasons
        .iter()
        .take(4)
        .map(|reason| reason.code.as_str())
        .collect::<Vec<_>>()
        .join(",");
    let suffix = if reasons.len() > 4 { ",..." } else { "" };
    format!(": filtered by {joined}{suffix}")
}

fn format_filtered_candidates(candidates: &[FilteredCandidateTrace]) -> String {
    if candidates.is_empty() {
        return String::new();
    }
    let joined = candidates
        .iter()
        .take(4)
        .map(|candidate| {
            let reasons = candidate
                .reasons
                .iter()
                .take(3)
                .map(|reason| reason.code.as_str())
                .collect::<Vec<_>>()
                .join(",");
            format!(
                "{}@{}[{reasons}]",
                candidate.exact_model, candidate.provider_instance_name
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    let suffix = if candidates.len() > 4 { "; ..." } else { "" };
    format!(": filtered candidates {joined}{suffix}")
}

impl Error for RoutingError {}

/// Filter reason of a candidate whose context window cannot hold the request.
pub(crate) const CONTEXT_LENGTH_INSUFFICIENT: &str = "context_length_insufficient";

impl RoutingError {
    /// The request does not fit: some candidate was filtered only because its
    /// context window cannot hold it, so a smaller request can route.
    pub(crate) fn is_context_length_insufficient(&self) -> bool {
        self.context_shortfall(|_| true).is_some()
    }

    pub(crate) fn context_shortfall(
        &self,
        usable: impl Fn(&str) -> bool,
    ) -> Option<ContextShortfall> {
        let only_context = |model: &str, reasons: &[FilterReasonTrace]| {
            let [reason] = reasons else { return None };
            reason.context.filter(|_| usable(model))
        };
        match self {
            Self::ExactModelUnavailable {
                exact_model,
                reasons,
            } => only_context(exact_model, reasons),
            Self::NoCandidate { filtered, .. } => filtered
                .iter()
                .filter_map(|candidate| only_context(&candidate.exact_model, &candidate.reasons))
                .max_by_key(|context| context.available_context_tokens),
            _ => None,
        }
    }
}

impl From<ModelRegistryError> for RoutingError {
    fn from(value: ModelRegistryError) -> Self {
        Self::Registry(value)
    }
}

pub(crate) struct Router<'a, Q> {
    registry: &'a ModelRegistry,
    policy: &'a PolicyEngine<Q>,
    runtime: &'a BTreeMap<String, CandidateRuntimeState>,
}

impl<'a, Q: QuotaSource> Router<'a, Q> {
    pub(crate) fn new(
        registry: &'a ModelRegistry,
        policy: &'a PolicyEngine<Q>,
        runtime: &'a BTreeMap<String, CandidateRuntimeState>,
    ) -> Self {
        Self {
            registry,
            policy,
            runtime,
        }
    }

    pub(crate) fn route(&self, request: &RoutingRequest) -> Result<RouteDecision, RoutingError> {
        let request = &normalized(self.registry, request);
        validate_request(request)?;
        if request.model.contains('@') {
            self.route_exact(request)
        } else {
            self.route_logical(request)
        }
    }

    /// Route a usecase to the exact model a layer chose for it: the model
    /// must meet the usecase's requirements as well as the request's.
    pub(crate) fn route_pinned(
        &self,
        request: &RoutingRequest,
        exact_model: &str,
    ) -> Result<RouteDecision, RoutingError> {
        let request = &normalized(self.registry, request);
        validate_request(request)?;
        let usecase = request.model.clone();
        if self
            .registry
            .exact_model(exact_model)
            .is_some_and(|model| !self.registry.admits(&usecase, model))
        {
            return Err(RoutingError::ExactModelUnavailable {
                exact_model: exact_model.to_owned(),
                reasons: vec![not_a_usecase_model(&usecase)],
            });
        }
        let mut pinned = with_task_requirements(self.registry, request, &usecase);
        pinned.model = exact_model.to_owned();
        let mut decision = self.route_exact(&pinned)?;
        decision.trace.requested_model = usecase.clone();
        decision.trace.requested_model_type = RouteModelKind::Logical;
        decision.trace.resolved_logical_path = Some(usecase);
        Ok(decision)
    }

    fn route_exact(&self, request: &RoutingRequest) -> Result<RouteDecision, RoutingError> {
        ExactModelName::parse(&request.model)
            .map_err(|_| RoutingError::InvalidExactModel(request.model.clone()))?;
        let model = self
            .registry
            .exact_model(&request.model)
            .ok_or_else(|| RoutingError::InvalidExactModel(request.model.clone()))?;
        let evaluated = self.evaluate_candidates(
            request,
            None,
            ModelDisable::default(),
            vec![RegistryCandidate {
                model: model.clone(),
                paths: Vec::new(),
                experimental: false,
                exact_model_weight: 1.0,
                provider_weight: 1.0,
            }],
        );
        if !evaluated.allowed.is_empty() {
            return self.finish(
                request,
                RouteModelKind::Exact,
                None,
                Vec::new(),
                Vec::new(),
                evaluated,
                AiccSchedulerProfile::Balanced,
            );
        }
        Err(RoutingError::ExactModelUnavailable {
            exact_model: request.model.clone(),
            reasons: evaluated
                .filtered
                .first()
                .map(|candidate| candidate.reasons.clone())
                .unwrap_or_default(),
        })
    }

    fn route_logical(&self, request: &RoutingRequest) -> Result<RouteDecision, RoutingError> {
        let initial_path = request.model.as_str();
        let effective_request = with_task_requirements(self.registry, request, initial_path);
        let request = &effective_request;
        let directory_disable = self.registry.disable_line(initial_path);
        let mut filtered = Vec::<FilteredCandidateTrace>::new();
        let set = self.registry.resolve_available_candidates(
            initial_path,
            request.api_type,
            &mut |logical_path, candidate| {
                let reasons =
                    self.filter_reasons(request, Some(logical_path), &directory_disable, candidate);
                if reasons.is_empty() {
                    return true;
                }
                if !filtered
                    .iter()
                    .any(|trace| trace.exact_model == candidate.model.exact_model.as_str())
                {
                    filtered.push(FilteredCandidateTrace {
                        exact_model: candidate.model.exact_model.as_str().to_owned(),
                        provider_instance_name: candidate
                            .model
                            .identity
                            .provider_instance_name
                            .clone(),
                        reasons,
                    });
                }
                false
            },
        )?;
        let mut evaluated = self.evaluate_candidates(
            request,
            Some(&set.resolved_logical_path),
            set.disable_line.clone(),
            set.candidates,
        );
        evaluated.before_count += filtered.len();
        evaluated.filtered.splice(0..0, filtered);
        if evaluated.allowed.is_empty() {
            return Err(RoutingError::NoCandidate {
                model: request.model.clone(),
                filtered: evaluated.filtered,
            });
        }
        self.finish(
            request,
            RouteModelKind::Logical,
            Some(set.resolved_logical_path),
            set.admissions,
            set.expansions,
            evaluated,
            set.scheduler_profile,
        )
    }

    /// Static task admission can remove a small local model before the
    /// router sees it. Explain only a context-only failure, after coverage
    /// has been decided, and never promote a rejected model to a route.
    fn explain_local_context(&self, request: &RoutingRequest, error: &mut RoutingError) {
        let RoutingError::NoCandidate { filtered, .. } = error else {
            return;
        };
        if self.policy.policy().locality_preference() != LocalityPreference::RequireLocal {
            return;
        }
        let path = &request.model;
        let effective =
            with_task_requirements(self.registry, &normalized(self.registry, request), path);
        let disable = self.registry.disable_line(path);
        for candidate in self
            .registry
            .context_limited_candidates(path, request.api_type)
        {
            let reasons = self.filter_reasons(&effective, Some(path), &disable, &candidate);
            if reasons.len() == 1 && reasons[0].context.is_some() {
                filtered.push(FilteredCandidateTrace {
                    exact_model: candidate.model.exact_model.to_string(),
                    provider_instance_name: candidate.model.identity.provider_instance_name,
                    reasons,
                });
            }
        }
    }

    fn filter_reasons(
        &self,
        request: &RoutingRequest,
        logical_path: Option<&str>,
        directory_disable: &ModelDisable,
        candidate: &RegistryCandidate,
    ) -> Vec<FilterReasonTrace> {
        let exact_model = candidate.model.exact_model.as_str();
        let provider = &candidate.model.identity.provider_instance_name;
        let mut reasons = hard_filter_model(request, &candidate.model, directory_disable);
        if let Some(path) =
            logical_path.filter(|path| !self.registry.admits(path, &candidate.model))
        {
            reasons.push(not_a_usecase_model(path));
        }
        if request.excluded_providers.contains(provider) {
            reasons.push(filter_reason(
                "provider_unavailable",
                "provider is treated as unavailable by the usecase's unavailable policy",
            ));
        }
        if request.excluded_models.contains(exact_model) {
            reasons.push(filter_reason(
                "model_pricier",
                "model is not known to cost no more than the unavailable model",
            ));
        }
        if !request.allow_experimental && candidate.experimental {
            reasons.push(filter_reason(
                "experimental_model_disabled",
                "experimental model requires explicit policy permission",
            ));
        }
        if candidate.provider_weight == 0.0 {
            reasons.push(filter_reason(
                "provider_weight_zero",
                "provider is disabled by its routing weight",
            ));
        }
        let Some(state) = self.runtime.get(exact_model) else {
            reasons.push(filter_reason(
                "provider_state_unavailable",
                "provider runtime state is unavailable",
            ));
            return reasons;
        };
        hard_filter_runtime(
            state,
            self.policy.policy().max_latency_ms.value,
            &mut reasons,
        );
        let policy_request = RequestPolicyInput {
            caller: &request.caller,
            method: &request.method,
            capability: request.capability.clone(),
            estimated_cost: state.estimated_cost.clone(),
            request_units: request.request_units,
        };
        let policy_candidate = CandidatePolicyInput {
            provider_instance_name: provider,
            api_type: request.api_type,
            logical_path,
            provider_privacy: state.provider_privacy,
            trust: state.trust.as_ref(),
            credential_scope: &state.credential_scope,
        };
        reasons.extend(
            self.policy
                .evaluate(&policy_request, &policy_candidate)
                .reasons
                .into_iter()
                .map(filter_reason_from_policy),
        );
        reasons
    }

    fn evaluate_candidates(
        &self,
        request: &RoutingRequest,
        logical_path: Option<&str>,
        directory_disable: ModelDisable,
        candidates: Vec<RegistryCandidate>,
    ) -> EvaluatedCandidates {
        let before_count = candidates.len();
        let mut allowed = Vec::new();
        let mut filtered = Vec::new();
        for (order, candidate) in candidates.into_iter().enumerate() {
            let reasons =
                self.filter_reasons(request, logical_path, &directory_disable, &candidate);
            let exact_model = candidate.model.exact_model.as_str();
            match self.runtime.get(exact_model) {
                Some(state) if reasons.is_empty() => allowed.push(PendingCandidate {
                    canonical_quality: canonical_quality(request, &candidate.model),
                    order,
                    state: state.clone(),
                    candidate,
                }),
                _ => filtered.push(FilteredCandidateTrace {
                    exact_model: exact_model.to_owned(),
                    provider_instance_name: candidate.model.identity.provider_instance_name.clone(),
                    reasons,
                }),
            }
        }
        EvaluatedCandidates {
            before_count,
            allowed,
            filtered,
            directory_disable,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(
        &self,
        request: &RoutingRequest,
        requested_kind: RouteModelKind,
        resolved_logical_path: Option<String>,
        admissions: Vec<AdmissionRecord>,
        expansions: Vec<ExpansionStep>,
        evaluated: EvaluatedCandidates,
        directory_profile: AiccSchedulerProfile,
    ) -> Result<RouteDecision, RoutingError> {
        let profile = if self.policy.policy().profile.source.is_some() {
            self.policy.policy().profile.value.clone()
        } else {
            directory_profile
        };
        let candidate_count_after_filter = evaluated.allowed.len();
        let weights = scheduler_weights(
            &profile,
            self.policy.policy().scheduler_profiles.value.as_ref(),
        )?;
        let mut ranked = score_candidates(
            evaluated.allowed,
            &weights,
            self.policy.policy().locality_preference(),
        );
        ranked.sort_by(compare_ranked);
        let selected = ranked.first().ok_or_else(|| RoutingError::NoCandidate {
            model: request.model.clone(),
            filtered: evaluated.filtered.clone(),
        })?;
        let selected_result = selected_route(selected, request, &evaluated.directory_disable);
        let selected_score = selected.score.clone();
        let trace = RoutingTrace {
            trace_id: request.trace_id.clone(),
            request_id: request.request_id.clone(),
            api_type: api_type_name(request.api_type),
            requested_model: request.model.clone(),
            requested_model_type: requested_kind,
            resolved_logical_path,
            selected_exact_model: selected_result.exact_model.clone(),
            selected_provider_instance_name: selected_result.provider_instance_name.clone(),
            candidate_count_before_filter: evaluated.before_count,
            candidate_count_after_filter,
            filtered_candidates: evaluated.filtered,
            ranked_candidates: ranked
                .iter()
                .enumerate()
                .map(|(index, candidate)| ranked_trace(candidate, index == 0))
                .collect(),
            usecase: None,
            fallback: None,
            scheduler_profile: scheduler_profile_name(&profile).into(),
            score_breakdown: score_breakdown(&selected_score, &weights),
            estimated_cost: selected_result.estimated_cost.clone(),
            warnings: selected_result
                .estimated_cost
                .is_none()
                .then(|| "Selected model has no verified cost estimate".to_owned())
                .into_iter()
                .collect(),
            logical_item_sources: logical_sources(&ranked),
            logical_admission: admission_trace(admissions),
            logical_expansion: expansion_trace(expansions),
            disabled_capabilities: disabled_features(
                &evaluated.directory_disable,
                &request.disable,
            ),
            user_summary: user_summary(selected, &profile),
        };
        Ok(RouteDecision {
            selected: selected_result,
            trace,
        })
    }
}

#[derive(Clone, Debug)]
struct PendingCandidate {
    candidate: RegistryCandidate,
    state: CandidateRuntimeState,
    canonical_quality: CanonicalMatchQuality,
    order: usize,
}

#[derive(Clone, Debug)]
struct EvaluatedCandidates {
    before_count: usize,
    allowed: Vec<PendingCandidate>,
    filtered: Vec<FilteredCandidateTrace>,
    directory_disable: ModelDisable,
}

#[derive(Clone, Debug)]
struct RankedCandidate {
    pending: PendingCandidate,
    score: ScoreComponents,
}

#[derive(Clone, Debug)]
struct ScoreComponents {
    inputs: ScoreInputs,
    final_score: f64,
}

/// Web search is only offered by an LLM task whose logical tree entry says
/// so (the task's disable line, merged later), or by an exact model the
/// caller asked for it. Specifications and families never offer it.
fn normalized(registry: &ModelRegistry, request: &RoutingRequest) -> RoutingRequest {
    let mut request = request.clone();
    request.disable.web_search |= request.api_type == ApiType::Llm
        && !registry.is_task(&request.model)
        && !(request.model.contains('@') && request.requirements.web_search);
    request
}

fn not_a_usecase_model(usecase: &str) -> FilterReasonTrace {
    filter_reason(
        "not_a_usecase_model",
        format!("{usecase} is served only by the models metadata lists for it"),
    )
}

/// The request with the hard requirements and disabled features of the task
/// at `path` merged in.
fn with_task_requirements(
    registry: &ModelRegistry,
    request: &RoutingRequest,
    path: &str,
) -> RoutingRequest {
    let mut effective_request = request.clone();
    let task = registry.logical_requirement(path);
    let task_disable = registry.disable_line(path);
    for feature in task_disable.feature_names() {
        effective_request.disable.set_feature_disabled(&feature);
    }
    effective_request.disable.min_context_tokens = effective_request
        .disable
        .min_context_tokens
        .max(task_disable.min_context_tokens);
    if let Some(decision) = &task.decision {
        effective_request
            .requirements
            .decision
            .get_or_insert_with(Default::default)
            .merge(decision);
    }
    for feature in task.feature_names() {
        effective_request
            .requirements
            .set_feature_required(&feature);
    }
    effective_request.requirements.min_context_tokens = effective_request
        .requirements
        .min_context_tokens
        .max(task.min_context_tokens);
    for (field, requirement) in task.canonical_fields {
        effective_request
            .requirements
            .canonical_fields
            .entry(field)
            .or_insert(requirement);
    }
    effective_request
}

fn validate_request(request: &RoutingRequest) -> Result<(), RoutingError> {
    if request.trace_id.trim().is_empty()
        || request.request_id.trim().is_empty()
        || request.model.trim().is_empty()
    {
        return Err(RoutingError::InvalidRequest(
            "trace_id, request_id, and model must not be empty".into(),
        ));
    }
    if request.method != request.api_type.typed_method() {
        return Err(RoutingError::InvalidRequest(
            "method does not match api_type".into(),
        ));
    }
    if request.capability != request.api_type.capability() {
        return Err(RoutingError::InvalidRequest(
            "capability does not match api_type".into(),
        ));
    }
    Ok(())
}

fn hard_filter_model(
    request: &RoutingRequest,
    model: &RegisteredModel,
    directory_disable: &ModelDisable,
) -> Vec<FilterReasonTrace> {
    let mut reasons = Vec::new();
    if !model.api_types.contains(&request.api_type) {
        reasons.push(filter_reason(
            "api_type_mismatch",
            "model does not support api_type",
        ));
    }
    if resolve_operation(model, request).is_none() {
        reasons.push(filter_reason(
            "operation_not_supported",
            "model has no operation for the canonical method or api_type",
        ));
    }
    if request.api_type == ApiType::Decision {
        let requirements = request.requirements.decision.clone().unwrap_or_default();
        for feature in requirements.features() {
            if model.capabilities.get(&feature).and_then(Value::as_bool) != Some(true) {
                reasons.push(filter_reason(
                    "required_feature_missing",
                    format!("model does not support {feature}"),
                ));
            }
        }
        for (limit, required) in requirements.limits() {
            if required > 0
                && model
                    .capabilities
                    .get(limit)
                    .and_then(Value::as_u64)
                    .unwrap_or_default()
                    < required
            {
                reasons.push(filter_reason(
                    "decision_limit_exceeded",
                    format!("model {limit} is below {required}"),
                ));
            }
        }
    }
    for feature in request.requirements.feature_names() {
        if request.disable.disables_feature(&feature)
            || directory_disable.disables_feature(&feature)
        {
            reasons.push(filter_reason(
                "required_feature_disabled",
                format!("required feature {feature} is disabled"),
            ));
        } else if !model
            .capabilities
            .get(&feature)
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            reasons.push(filter_reason(
                "required_feature_missing",
                format!("model does not support required feature {feature}"),
            ));
        }
    }
    let estimated = request
        .estimated_input_tokens
        .map(|input| input.saturating_add(request.estimated_output_tokens.unwrap_or_default()));
    if let Some(required) = request.requirements.min_context_tokens.max(estimated) {
        let available = model
            .capabilities
            .get("max_context_tokens")
            .and_then(Value::as_u64)
            .filter(|tokens| *tokens > 0);
        if available.unwrap_or_default() < required {
            reasons.push(FilterReasonTrace {
                code: CONTEXT_LENGTH_INSUFFICIENT.into(),
                summary: format!("model context length is below {required}"),
                context: Some(ContextShortfall {
                    required_context_tokens: required,
                    available_context_tokens: available,
                }),
            });
        }
    }
    if let Some(required) = request.estimated_output_tokens {
        let available = model
            .capabilities
            .get("max_output_tokens")
            .and_then(Value::as_u64)
            .unwrap_or_default();
        if available < required {
            reasons.push(filter_reason(
                "output_length_insufficient",
                format!("model output length is below {required}"),
            ));
        }
    }
    for (pointer, requirement) in &request.requirements.canonical_fields {
        let resolved = resolve_canonical_field(model.canonical_fields.get(pointer), requirement);
        if !resolved.satisfies(requirement) {
            reasons.push(filter_reason(
                "canonical_field_unsatisfied",
                format!("model cannot satisfy canonical field {pointer}"),
            ));
        }
    }
    if request.api_type == ApiType::VideoGenerate {
        match crate::video::VideoGenerationContract::from_capabilities(&model.capabilities) {
            None => reasons.push(filter_reason(
                "video_contract_missing",
                "model declares no video generation contract",
            )),
            Some(contract) => {
                if let Some(requirement) = &request.requirements.video {
                    for unmet in crate::video::unmet_requirements(
                        &contract,
                        requirement,
                        &request.video_clips,
                    ) {
                        reasons.push(filter_reason(
                            "video_requirement_unsatisfied",
                            format!("{}: {}", unmet.field, unmet.reason),
                        ));
                    }
                }
            }
        }
    }
    reasons
}

fn canonical_quality(request: &RoutingRequest, model: &RegisteredModel) -> CanonicalMatchQuality {
    request
        .requirements
        .canonical_fields
        .iter()
        .map(|(pointer, requirement)| {
            resolve_canonical_field(model.canonical_fields.get(pointer), requirement).quality
        })
        .min()
        .unwrap_or(CanonicalMatchQuality::Exact)
}

fn hard_filter_runtime(
    state: &CandidateRuntimeState,
    max_latency_ms: Option<u64>,
    reasons: &mut Vec<FilterReasonTrace>,
) {
    if !state.enabled {
        reasons.push(filter_reason("provider_disabled", "provider is disabled"));
    }
    if !state.credential_available {
        reasons.push(filter_reason(
            "credential_unavailable",
            "provider credential is unavailable",
        ));
    }
    if let Some(max_latency_ms) = max_latency_ms {
        match state.p95_latency_ms {
            Some(latency)
                if latency.is_finite() && latency >= 0.0 && latency <= max_latency_ms as f64 => {}
            Some(latency) if latency.is_finite() && latency >= 0.0 => reasons.push(filter_reason(
                "latency_ceiling_exceeded",
                format!("provider p95 latency exceeds {max_latency_ms} ms"),
            )),
            _ => reasons.push(filter_reason(
                "latency_unavailable",
                "provider p95 latency is unavailable",
            )),
        }
    }
}

fn resolve_operation<'a>(model: &'a RegisteredModel, request: &RoutingRequest) -> Option<&'a str> {
    model
        .operations
        .get(&request.method)
        .or_else(|| model.operations.get(&api_type_name(request.api_type)))
        .map(String::as_str)
        .filter(|operation| !operation.trim().is_empty())
}

fn scheduler_weights(
    profile: &AiccSchedulerProfile,
    config: Option<&AiccSchedulerProfileConfig>,
) -> Result<AiccSchedulerProfileWeights, RoutingError> {
    let configured = config.and_then(|config| match profile {
        AiccSchedulerProfile::LatencyFirst => config.latency_first.as_ref(),
        AiccSchedulerProfile::QualityFirst => config.quality_first.as_ref(),
        AiccSchedulerProfile::Balanced => config.balanced.as_ref(),
        AiccSchedulerProfile::LocalFirst => config.local_first.as_ref(),
        AiccSchedulerProfile::StrictLocal => config.strict_local.as_ref(),
    });
    let weights = configured
        .cloned()
        .unwrap_or_else(|| default_weights(profile));
    let values = [
        weights.quality,
        weights.preference,
        weights.cache,
        weights.local,
    ];
    if values
        .iter()
        .any(|weight| !weight.is_finite() || *weight < 0.0)
        || values.iter().all(|weight| *weight == 0.0)
    {
        return Err(RoutingError::InvalidRequest(
            "scheduler weights must be finite, non-negative, and not all zero".into(),
        ));
    }
    Ok(weights)
}

fn default_weights(profile: &AiccSchedulerProfile) -> AiccSchedulerProfileWeights {
    // Price never ranks candidates: it only decides `not_pricier`, the
    // cost ceiling and what is shown (design/aicc/aicc_router.md §10.4).
    let values = match profile {
        AiccSchedulerProfile::LatencyFirst => (0.0, 0.5, 0.0, 0.5),
        AiccSchedulerProfile::QualityFirst => (0.7, 0.3, 0.0, 0.0),
        AiccSchedulerProfile::Balanced => (0.5, 0.5, 0.0, 0.0),
        AiccSchedulerProfile::LocalFirst => (0.0, 0.3, 0.0, 0.7),
        AiccSchedulerProfile::StrictLocal => (0.5, 0.5, 0.0, 0.0),
    };
    AiccSchedulerProfileWeights {
        quality: values.0,
        preference: values.1,
        cache: values.2,
        local: values.3,
    }
}

fn score_candidates(
    candidates: Vec<PendingCandidate>,
    weights: &AiccSchedulerProfileWeights,
    locality: LocalityPreference,
) -> Vec<RankedCandidate> {
    let cache = candidates
        .iter()
        .map(|candidate| candidate.state.cache_hit_probability)
        .collect::<Vec<_>>();
    let configured_weights = candidates
        .iter()
        .map(|candidate| {
            Some(candidate.candidate.exact_model_weight * candidate.candidate.provider_weight)
        })
        .collect::<Vec<_>>();
    let cache_scores = normalize(&cache, true);
    let preference_scores = normalize(&configured_weights, true);
    candidates
        .into_iter()
        .enumerate()
        .map(|(index, pending)| {
            let local = match locality {
                LocalityPreference::PreferLocal if !pending.state.is_local() => 1.0,
                _ => 0.0,
            };
            let inputs = ScoreInputs {
                quality: canonical_quality_score(pending.canonical_quality),
                preference: preference_scores[index],
                cache: cache_scores[index],
                local,
            };
            let final_score = weighted_score(&inputs, weights);
            RankedCandidate {
                pending,
                score: ScoreComponents {
                    inputs,
                    final_score,
                },
            }
        })
        .collect()
}

fn canonical_quality_score(quality: CanonicalMatchQuality) -> f64 {
    match quality {
        CanonicalMatchQuality::Exact => 0.0,
        CanonicalMatchQuality::Fuzzy => 0.25,
        CanonicalMatchQuality::Default => 0.5,
        CanonicalMatchQuality::Prompt => 0.75,
        CanonicalMatchQuality::Unsupported => 1.0,
    }
}

fn normalize(values: &[Option<f64>], invert: bool) -> Vec<f64> {
    let valid = values
        .iter()
        .flatten()
        .copied()
        .filter(|value| value.is_finite() && *value >= 0.0)
        .collect::<Vec<_>>();
    let min = valid.iter().copied().reduce(f64::min);
    let max = valid.iter().copied().reduce(f64::max);
    values
        .iter()
        .map(|value| match (value, min, max) {
            (Some(value), Some(min), Some(max)) if value.is_finite() && *value >= 0.0 => {
                let normalized = if (max - min).abs() < EPSILON {
                    if invert {
                        1.0
                    } else {
                        0.0
                    }
                } else {
                    (*value - min) / (max - min)
                };
                if invert {
                    1.0 - normalized
                } else {
                    normalized
                }
            }
            _ => 1.0,
        })
        .collect()
}

fn weighted_score(inputs: &ScoreInputs, weights: &AiccSchedulerProfileWeights) -> f64 {
    inputs.quality * weights.quality
        + inputs.preference * weights.preference
        + inputs.cache * weights.cache
        + inputs.local * weights.local
}

fn compare_ranked(left: &RankedCandidate, right: &RankedCandidate) -> std::cmp::Ordering {
    left.score
        .final_score
        .total_cmp(&right.score.final_score)
        .then_with(|| left.pending.order.cmp(&right.pending.order))
}

fn selected_route(
    candidate: &RankedCandidate,
    request: &RoutingRequest,
    directory_disable: &ModelDisable,
) -> SelectedRoute {
    let model = &candidate.pending.candidate.model;
    let binding = crate::protocol::BindingRef::parse(
        resolve_operation(model, request).expect("ranked model has operation"),
        &model.identity.protocol_adapter_id,
    );
    SelectedRoute {
        exact_model: model.exact_model.as_str().into(),
        model_uid: model.model_uid.as_stable_string(),
        provider_instance_name: model.identity.provider_instance_name.clone(),
        provider_profile_id: model.identity.provider_profile_id.clone(),
        protocol_adapter_id: binding.protocol_adapter_id,
        model_driver_id: model.identity.model_driver_id.clone(),
        origin_model_id: model.identity.origin_model_id.clone(),
        provider_model_id: model.identity.provider_model_id.clone(),
        operation: binding.operation_id,
        inventory_revision: model.inventory_revision.clone(),
        enabled_capabilities: enabled_features(model, directory_disable, &request.disable),
        disabled_capabilities: disabled_features(directory_disable, &request.disable),
        input_limits: input_limits(&model.capabilities),
        input_mime_types: input_mime_types(&model.capabilities),
        estimated_cost: candidate.pending.state.estimated_cost.clone(),
        final_score: candidate.score.final_score,
    }
}

/// The numeric input ceilings a caller weighs a file against
/// (`buckyos_api::media_fit`), read from the registered model, whose
/// capabilities already carry the Provider's `capability_limits`.
pub(crate) fn input_limits(capabilities: &BTreeMap<String, Value>) -> BTreeMap<String, u64> {
    buckyos_api::media_fit::limit_keys::ALL
        .iter()
        .filter_map(|key| {
            capabilities
                .get(*key)
                .and_then(Value::as_u64)
                .filter(|limit| *limit > 0)
                .map(|limit| (key.to_string(), limit))
        })
        .collect()
}

/// The MIME types a model takes per input kind, from `<kind>.mime_types`.
/// A kind without the list takes any MIME of that kind.
pub(crate) fn input_mime_types(
    capabilities: &BTreeMap<String, Value>,
) -> BTreeMap<String, Vec<String>> {
    buckyos_api::media_fit::MIME_TYPE_KINDS
        .iter()
        .filter_map(|kind| {
            let mimes = capabilities
                .get(&buckyos_api::media_fit::mime_types_key(kind))?
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>();
            Some((kind.to_string(), mimes))
        })
        .collect()
}

fn enabled_features(
    model: &RegisteredModel,
    directory_disable: &ModelDisable,
    request_disable: &ModelDisable,
) -> Vec<Feature> {
    let mut result = model
        .capabilities
        .iter()
        .filter_map(|(name, value)| {
            value
                .as_bool()
                .filter(|supported| *supported)
                .filter(|_| !directory_disable.disables_feature(name))
                .filter(|_| !request_disable.disables_feature(name))
                .map(|_| name.clone())
        })
        .collect::<Vec<_>>();
    result.sort();
    result
}

fn disabled_features(directory: &ModelDisable, request: &ModelDisable) -> Vec<Feature> {
    [
        ("streaming", directory.streaming || request.streaming),
        (
            features::TOOL_CALL,
            directory.tool_call || request.tool_call,
        ),
        (
            features::JSON_SCHEMA,
            directory.json_schema || request.json_schema,
        ),
        (
            features::WEB_SEARCH,
            directory.web_search || request.web_search,
        ),
        (features::VISION, directory.vision || request.vision),
        (
            features::IMAGE_GENERATION,
            directory.image_generation || request.image_generation,
        ),
    ]
    .into_iter()
    .filter(|(_, disabled)| *disabled)
    .map(|(name, _)| name.to_owned())
    .collect()
}

fn ranked_trace(candidate: &RankedCandidate, selected: bool) -> RankedCandidateTrace {
    RankedCandidateTrace {
        exact_model: candidate
            .pending
            .candidate
            .model
            .exact_model
            .as_str()
            .into(),
        provider_instance_name: candidate
            .pending
            .candidate
            .model
            .identity
            .provider_instance_name
            .clone(),
        default_order: candidate.pending.order,
        item_weights: candidate
            .pending
            .candidate
            .paths
            .first()
            .map(|path| path.weights.clone())
            .unwrap_or_default(),
        exact_model_weight: candidate.pending.candidate.exact_model_weight,
        provider_weight: candidate.pending.candidate.provider_weight,
        score_inputs: candidate.score.inputs.clone(),
        final_score: candidate.score.final_score,
        selected,
    }
}

fn score_breakdown(
    score: &ScoreComponents,
    weights: &AiccSchedulerProfileWeights,
) -> ScoreBreakdown {
    ScoreBreakdown {
        quality: score.inputs.quality * weights.quality,
        preference: score.inputs.preference * weights.preference,
        cache: score.inputs.cache * weights.cache,
        local: score.inputs.local * weights.local,
        final_score: score.final_score,
    }
}

fn logical_sources(candidates: &[RankedCandidate]) -> Vec<LogicalItemSourceTrace> {
    let mut result = BTreeSet::new();
    for candidate in candidates {
        let exact = candidate.pending.candidate.model.exact_model.as_str();
        for path in &candidate.pending.candidate.paths {
            for source in &path.sources {
                result.insert((
                    exact.to_owned(),
                    logical_item_source_name(*source).to_owned(),
                ));
            }
        }
    }
    result
        .into_iter()
        .map(|(exact_model, source)| LogicalItemSourceTrace {
            exact_model,
            source,
        })
        .collect()
}

fn admission_trace(admissions: Vec<AdmissionRecord>) -> Vec<LogicalAdmissionTrace> {
    admissions
        .into_iter()
        .map(|admission| {
            let provider_model_id = admission
                .exact_model
                .split_once('@')
                .map(|(model, _)| model.split_once(':').map_or(model, |(base, _)| base))
                .unwrap_or(&admission.exact_model)
                .to_owned();
            LogicalAdmissionTrace {
                logical_path: admission.logical_path,
                exact_model: admission.exact_model,
                provider_model_id,
                admitted: admission.admitted,
                missing_requirements: admission.missing_requirements,
            }
        })
        .collect()
}

fn expansion_trace(expansions: Vec<ExpansionStep>) -> Vec<LogicalExpansionTrace> {
    expansions
        .into_iter()
        .map(|step| LogicalExpansionTrace {
            logical_path: step.logical_path,
            max_weight: step.max_weight,
            items: step
                .items
                .into_iter()
                .map(|item| LogicalExpansionItemTrace {
                    name: item.name,
                    target: item.target,
                    weight: item.weight,
                    weight_source: logical_item_source_name(item.weight_source).to_owned(),
                    state: match item.state {
                        ExpansionState::Expanded => "expanded",
                        ExpansionState::Unavailable => "unavailable",
                        ExpansionState::NotExpanded => "not_expanded",
                    }
                    .to_owned(),
                })
                .collect(),
        })
        .collect()
}

fn user_summary(selected: &RankedCandidate, profile: &AiccSchedulerProfile) -> UserFacingRouteSummary {
    let model = &selected.pending.candidate.model;
    let provider_origin = if selected.pending.state.is_local() {
        "local"
    } else if selected
        .pending
        .state
        .trust
        .as_ref()
        .is_some_and(|trust| trust.provider_type == ProviderType::CloudApi)
    {
        "cloud"
    } else {
        "proxy_unknown"
    };
    let reason = match profile {
        AiccSchedulerProfile::LatencyFirst => "按延迟优先策略选择",
        AiccSchedulerProfile::QualityFirst => "按最高质量策略选择",
        AiccSchedulerProfile::Balanced => "按均衡策略选择",
        AiccSchedulerProfile::LocalFirst => "按本地优先策略选择",
        AiccSchedulerProfile::StrictLocal => "高隐私策略只允许本地 Provider",
    };
    UserFacingRouteSummary {
        display_name: model.exact_model.as_str().into(),
        model_family: model.identity.model_driver_id.clone(),
        provider_origin: provider_origin.into(),
        reason_short: reason.into(),
        was_fallback: false,
        was_failover: false,
    }
}

fn filter_reason(code: impl Into<String>, summary: impl Into<String>) -> FilterReasonTrace {
    FilterReasonTrace {
        code: code.into(),
        summary: summary.into(),
        context: None,
    }
}

fn filter_reason_from_policy(reason: PolicyReason) -> FilterReasonTrace {
    filter_reason(reason.code.as_str(), reason.summary)
}

fn api_type_name(api_type: ApiType) -> String {
    serde_json::to_value(api_type)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .expect("ApiType serialization is a string")
}

fn scheduler_profile_name(profile: &AiccSchedulerProfile) -> &'static str {
    match profile {
        AiccSchedulerProfile::LatencyFirst => "latency_first",
        AiccSchedulerProfile::QualityFirst => "quality_first",
        AiccSchedulerProfile::Balanced => "balanced",
        AiccSchedulerProfile::LocalFirst => "local_first",
        AiccSchedulerProfile::StrictLocal => "strict_local",
    }
}

#[cfg(test)]
mod tests;
