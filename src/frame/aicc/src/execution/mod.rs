use crate::call::ResolvedProviderCall;
use crate::catalog::{
    Pricing, PricingTierStep, PricingTiers, PricingTimeWindow, PricingUnit, TierDimension, TierMode,
};
use crate::error::{NativeTaskResumeError, MAX_SAME_MODEL_RETRY_DELAY};
use crate::protocol::{
    cancellation_pair, CancelHandle, Cancellation, NativeTaskHandle, NativeTaskState,
    ProtocolError, ProtocolErrorKind, ProtocolEvent, ProtocolOutput, ProtocolStream,
};
use crate::resource::ResourceAccessContext;
use async_trait::async_trait;
use buckyos_api::{
    ActorRef, AiArtifact, AiCost, AiUsage, AiccAttribution, AiccComputeProgress,
    AiccComputeTaskData, AiccComputeTaskRequest, AiccError, AiccErrorCode, ApiType, AuthTarget,
    Capability, InferenceLookupResponse, InferenceState, InferenceUsageStatus,
    UpstreamCancelStatus,
};
use futures_util::{future::join_all, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const DEFAULT_IDEMPOTENCY_WINDOW_MS: u64 = 24 * 60 * 60 * 1_000;
const MAX_SAME_MODEL_ATTEMPTS: usize = 2;
const DEFAULT_SAME_MODEL_RETRY_DELAY: Duration = Duration::from_millis(100);
const TASK_RESULT_PAYLOAD_MARGIN_BYTES: usize = 64 * 1024;
/// Ceiling for a result reported through `runner_complete`. It is derived
/// from the shared kRPC default because that is **TaskMgr's** body limit; the
/// AICC service accepts far larger requests (`service::AICC_MAX_RPC_BODY_SIZE`)
/// and this constant must not follow that value.
const MAX_TASK_RESULT_PAYLOAD_BYTES: usize =
    buckyos_http_server::DEFAULT_MAX_RPC_BODY_SIZE - TASK_RESULT_PAYLOAD_MARGIN_BYTES;
/// Largest serialized request stored verbatim as the TaskMgr task input
/// (`input.request.request`). Beyond this, `task_request_view` keeps only a
/// summary so a long context is neither persisted once per inference nor
/// pushed through TaskMgr's own 1 MiB body limit.
pub(crate) const MAX_TASK_REQUEST_INLINE_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct IdempotencyScope {
    pub tenant_id: String,
    pub method: String,
    pub key: String,
}

impl IdempotencyScope {
    pub(crate) fn new(
        tenant_id: impl Into<String>,
        method: impl Into<String>,
        key: impl Into<String>,
    ) -> Result<Self, AiccError> {
        let scope = Self {
            tenant_id: tenant_id.into(),
            method: method.into(),
            key: key.into(),
        };
        if scope.tenant_id.trim().is_empty()
            || scope.method.trim().is_empty()
            || scope.key.trim().is_empty()
            || scope.key.len() > 256
        {
            return Err(aicc_error(
                AiccErrorCode::InvalidRequest,
                "idempotency scope is invalid",
                false,
            ));
        }
        Ok(scope)
    }
}

fn idempotency_conflict() -> AiccError {
    aicc_error(
        AiccErrorCode::IdempotencyConflict,
        "idempotency key was already used with a different canonical request body",
        false,
    )
}

pub(crate) fn canonical_body_fingerprint(body: &Value) -> Result<String, AiccError> {
    let mut body = body.clone();
    if let Value::Object(object) = &mut body {
        object.remove("idempotency_key");
    }
    let canonical = canonicalize_json(body);
    let encoded = serde_json::to_vec(&canonical).map_err(|_| {
        aicc_error(
            AiccErrorCode::InvalidRequest,
            "canonical request body cannot be serialized",
            false,
        )
    })?;
    Ok(hex_digest(&encoded))
}

fn canonicalize_json(value: Value) -> Value {
    match value {
        Value::Object(object) => {
            let ordered = object
                .into_iter()
                .map(|(key, value)| (key, canonicalize_json(value)))
                .collect::<BTreeMap<_, _>>();
            Value::Object(ordered.into_iter().collect::<Map<_, _>>())
        }
        Value::Array(values) => Value::Array(values.into_iter().map(canonicalize_json).collect()),
        value => value,
    }
}

fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn credential_reference_fingerprint(reference: &str) -> String {
    let digest = Sha256::digest(reference.as_bytes());
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ExecutionState {
    Submitted,
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl ExecutionState {
    pub(crate) fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }
}

impl From<NativeTaskState> for ExecutionState {
    fn from(value: NativeTaskState) -> Self {
        match value {
            NativeTaskState::Submitted => Self::Submitted,
            NativeTaskState::Queued => Self::Queued,
            NativeTaskState::Running => Self::Running,
            NativeTaskState::Succeeded => Self::Succeeded,
            NativeTaskState::Failed => Self::Failed,
            NativeTaskState::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ExecutionOutput {
    pub value: Value,
    pub usage: AiUsage,
    pub cost: Option<AiCost>,
    pub artifacts: Vec<AiArtifact>,
}

pub(crate) fn task_result_payload(output: &ExecutionOutput) -> Result<Value, AiccError> {
    Ok(serde_json::json!({
        "result": {
            "output": serde_json::to_value(output).map_err(|_| {
                aicc_error(
                    AiccErrorCode::InternalError,
                    "execution result could not be serialized",
                    false,
                )
            })?
        }
    }))
}

fn check_result_payload(output: &ExecutionOutput, retriable: bool) -> Result<(), AiccError> {
    let payload = task_result_payload(output)?;
    let serialized_bytes = serde_json::to_vec(&payload)
        .map_err(|_| {
            aicc_error(
                AiccErrorCode::InternalError,
                "execution result could not be serialized",
                false,
            )
        })?
        .len();
    if serialized_bytes <= MAX_TASK_RESULT_PAYLOAD_BYTES {
        return Ok(());
    }
    let mut error = aicc_error(
        AiccErrorCode::InternalError,
        "AICC result exceeds the TaskMgr payload limit",
        retriable,
    );
    error.details = Some(serde_json::json!({
        "serialized_bytes": serialized_bytes,
        "max_bytes": MAX_TASK_RESULT_PAYLOAD_BYTES,
        "finish_reason": output.value.get("finish_reason"),
        "output_tokens": output.usage.output_tokens,
    }));
    Err(error)
}

impl TryFrom<ProtocolOutput> for ExecutionOutput {
    type Error = AiccError;

    fn try_from(value: ProtocolOutput) -> Result<Self, Self::Error> {
        let usage_empty = value
            .usage
            .as_ref()
            .is_none_or(|usage| *usage == AiUsage::default());
        let usage = if usage_empty {
            log::warn!(
                "provider completed successfully without usage; billing for this completion is unknown"
            );
            AiUsage::default()
        } else {
            value.usage.unwrap_or_default()
        };
        Ok(Self {
            value: value.value,
            usage,
            cost: None,
            artifacts: value.artifacts,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PinnedProviderTask {
    pub runtime_generation: u64,
    pub origin_provider: String,
    pub origin_model: String,
    pub exact_model: String,
    pub provider_model_id: String,
    pub provider_instance_name: String,
    pub protocol_adapter_id: String,
    pub operation: String,
    pub api_type: ApiType,
    pub remote_task_id: Option<String>,
    pub result_artifacts: BTreeMap<String, crate::protocol::ProviderArtifactRef>,
    pub cancel_supported: bool,
    pub resume: Option<NativeTaskResumeDescriptor>,
    pub pricing: Option<PinnedPricingSnapshot>,
    /// Where the pinned Provider price came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pricing_origin: Option<crate::call::PricingOrigin>,
    pub reported_cost_currency: Option<String>,
    /// Credit charge plan of the attempt this binding was started by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge: Option<crate::policy::ChargePlan>,
    /// The exact model the usecase's unavailable policy replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_from: Option<String>,
    /// Length of a speech recognition input, read from its bytes; it stands
    /// in for the duration when the Provider reports none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_audio_seconds: Option<f64>,
}

/// Seconds of the audio a speech recognition call sends, when its bytes are
/// in this process (a URL handed over as is is never fetched for this).
fn measured_input_audio_seconds(call: &ResolvedProviderCall) -> Option<f64> {
    let buckyos_api::AiccCall::AudioSpeechRecognition(request) = &call.input.canonical_request
    else {
        return None;
    };
    let resource = call.context.materialized_resource(&request.audio).ok()?;
    if resource.bytes.is_empty() {
        return None;
    }
    crate::media::probe(&resource.bytes)
        .ok()
        .filter(|facts| facts.has_audio)?
        .duration_seconds
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
}

impl PinnedProviderTask {
    /// Usage dimensions the Provider left out but this call measured itself.
    fn fill_measured_usage(&self, output: &mut ProtocolOutput) {
        if let Some(seconds) = self.input_audio_seconds {
            let usage = output.usage.get_or_insert_with(AiUsage::default);
            usage.audio_seconds = usage.audio_seconds.or(Some(seconds));
        }
    }

    fn completion_cost(&self, usage: &AiUsage) -> Option<AiCost> {
        if let Some(cost) = self.reported_cost(usage) {
            return Some(cost);
        }
        self.pricing.as_ref()?.completion_cost(usage)
    }

    fn reported_cost(&self, usage: &AiUsage) -> Option<AiCost> {
        let (Some(currency), Some(amount)) = (&self.reported_cost_currency, usage.reported_cost)
        else {
            return None;
        };
        (!invalid_price(amount)).then(|| AiCost {
            currency: currency.clone(),
            amount,
        })
    }

    /// The origin of the pinned price, when the cost of `usage` comes from
    /// it rather than from the Provider's own report.
    fn cost_origin(&self, usage: &AiUsage) -> Option<crate::call::PricingOrigin> {
        if self.reported_cost(usage).is_some() {
            return None;
        }
        self.pricing.as_ref()?;
        self.pricing_origin.clone()
    }

    fn from_call(runtime_generation: u64, call: &ResolvedProviderCall) -> Result<Self, AiccError> {
        Ok(Self {
            runtime_generation,
            origin_provider: call.context.state_coordinate.origin_provider.clone(),
            origin_model: call.context.state_coordinate.origin_model.clone(),
            exact_model: call.exact_model.clone(),
            provider_model_id: call.provider_model_id.clone(),
            provider_instance_name: call.provider_instance_name.clone(),
            protocol_adapter_id: call.protocol_adapter_id.clone(),
            operation: call.operation.clone(),
            api_type: call.api_type,
            remote_task_id: None,
            result_artifacts: BTreeMap::new(),
            cancel_supported: false,
            resume: None,
            pricing: PinnedPricingSnapshot::from_call(call)?,
            pricing_origin: call.pricing.origin(),
            reported_cost_currency: call.reported_cost_currency.clone(),
            charge: None,
            fallback_from: call.fallback_from.clone(),
            input_audio_seconds: measured_input_audio_seconds(call),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PinnedPricingSnapshot {
    pub currency: String,
    pub basis: PinnedPricingBasis,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum PinnedPricingBasis {
    Tokens {
        input_token: Option<f64>,
        cache_input_token: Option<f64>,
        cache_write_input_token: Option<f64>,
        cache_write_1h_input_token: Option<f64>,
        audio_input_token: Option<f64>,
        image_input_token: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        video_input_token: Option<f64>,
        audio_output_token: Option<f64>,
        image_output_token: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        video_output_token: Option<f64>,
        output_token: Option<f64>,
        tiers: Option<PricingTiers>,
        /// Unit charges on top of the token charge, such as a per-request fee.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        addons: Vec<crate::catalog::PricingAddon>,
    },
    Units {
        unit: PricingUnit,
        amount: f64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        addons: Vec<crate::catalog::PricingAddon>,
    },
}

/// Monday-based weekday (0 = Monday) and minute-of-day for `now` on the clock implied
/// by `utc_offset_minutes`. Derived from the epoch directly so no timezone database is
/// needed; this means the offset is fixed rather than DST-aware, which is called out in
/// the pricing contract.
fn local_clock(now: std::time::SystemTime, utc_offset_minutes: i32) -> Option<(u8, i64)> {
    let secs = now
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs()
        .min(i64::MAX as u64) as i64;
    let local = secs + i64::from(utc_offset_minutes) * 60;
    let day = local.div_euclid(86_400);
    let minute = local.rem_euclid(86_400) / 60;
    // 1970-01-01 was a Thursday.
    let weekday = u8::try_from((day + 3).rem_euclid(7)).ok()?;
    Some((weekday, minute))
}

fn parse_clock(value: &str) -> Option<i64> {
    let (hour, minute) = value.trim().split_once(':')?;
    let hour: i64 = hour.trim().parse().ok()?;
    let minute: i64 = minute.trim().parse().ok()?;
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) {
        return None;
    }
    Some(hour * 60 + minute)
}

fn time_window_matches(window: &PricingTimeWindow, now: std::time::SystemTime) -> bool {
    let (Some((weekday, minute)), Some(from), Some(to)) = (
        local_clock(now, window.utc_offset_minutes),
        parse_clock(&window.from),
        parse_clock(&window.to),
    ) else {
        return false;
    };
    if from == to {
        return false;
    }
    let in_range = if from < to {
        minute >= from && minute < to
    } else {
        minute >= from || minute < to
    };
    if !in_range {
        return false;
    }
    match &window.days {
        Some(days) => days.is_empty() || days.iter().any(|day| day.index() == weekday),
        None => true,
    }
}

/// First matching window wins; `validate_pricing_time_windows` guarantees windows on one
/// pricing never overlap, so the choice is unambiguous.
fn active_time_window<'a>(
    windows: &'a [PricingTimeWindow],
    now: std::time::SystemTime,
) -> Option<&'a PricingTimeWindow> {
    windows
        .iter()
        .find(|window| time_window_matches(window, now))
}

/// Fold a matched window over the base pricing: only fields the window declares override
/// the base rates, so a provider lists just what changes (for example a peak surcharge).
fn apply_time_window(base: &Pricing, window: Option<&PricingTimeWindow>) -> Pricing {
    let Some(window) = window else {
        return base.clone();
    };
    Pricing {
        currency: base.currency.clone(),
        source_url: base.source_url.clone(),
        verified_at: base.verified_at.clone(),
        ratio_exception: base.ratio_exception.clone(),
        input_token: window.input_token.or(base.input_token),
        output_token: window.output_token.or(base.output_token),
        cache_input_token: window.cache_input_token.or(base.cache_input_token),
        cache_write_input_token: window
            .cache_write_input_token
            .or(base.cache_write_input_token),
        cache_write_1h_input_token: window
            .cache_write_1h_input_token
            .or(base.cache_write_1h_input_token),
        audio_input_token: window.audio_input_token.or(base.audio_input_token),
        image_input_token: window.image_input_token.or(base.image_input_token),
        video_input_token: window.video_input_token.or(base.video_input_token),
        audio_output_token: window.audio_output_token.or(base.audio_output_token),
        image_output_token: window.image_output_token.or(base.image_output_token),
        video_output_token: window.video_output_token.or(base.video_output_token),
        estimated_cost: base.estimated_cost,
        unit: window.unit.or(base.unit),
        amount: window.amount.or(base.amount),
        rules: base.rules.clone(),
        tiers: base.tiers.clone(),
        // Already resolved; clearing prevents a second pass from re-applying it.
        time_windows: Vec::new(),
        addons: base.addons.clone(),
    }
}

impl PinnedPricingSnapshot {
    fn from_call(call: &ResolvedProviderCall) -> Result<Option<Self>, AiccError> {
        let Some(base_pricing) = call.pricing.pricing.as_ref() else {
            return Ok(None);
        };
        Self::from_pricing(
            base_pricing,
            call.pricing.matched_amount,
            std::time::SystemTime::now(),
        )
    }

    pub(crate) fn from_pricing(
        base_pricing: &Pricing,
        matched_amount: Option<f64>,
        now: std::time::SystemTime,
    ) -> Result<Option<Self>, AiccError> {
        // Peak/off-peak billing is decided by wall-clock time, so it is pinned
        // here at request time. Tier selection still has to wait for the usage
        // numbers, which only exist once the response lands.
        let effective = apply_time_window(
            base_pricing,
            active_time_window(&base_pricing.time_windows, now),
        );
        let pricing = &effective;
        let currency = pricing.currency.trim().to_ascii_uppercase();
        if currency.is_empty()
            || pricing
                .addons
                .iter()
                .any(|addon| invalid_price(addon.amount))
        {
            return Err(invalid_pinned_pricing());
        }
        let basis = if pricing.has_token_rates() {
            if pricing.unit.is_some()
                || pricing.input_token.is_some_and(invalid_price)
                || pricing.cache_input_token.is_some_and(invalid_price)
                || pricing.output_token.is_some_and(invalid_price)
            {
                return Err(invalid_pinned_pricing());
            }
            PinnedPricingBasis::Tokens {
                input_token: pricing.input_token,
                cache_input_token: pricing.cache_input_token,
                cache_write_input_token: pricing.cache_write_input_token,
                cache_write_1h_input_token: pricing.cache_write_1h_input_token,
                audio_input_token: pricing.audio_input_token,
                image_input_token: pricing.image_input_token,
                video_input_token: pricing.video_input_token,
                audio_output_token: pricing.audio_output_token,
                image_output_token: pricing.image_output_token,
                video_output_token: pricing.video_output_token,
                output_token: pricing.output_token,
                tiers: pricing.tiers.clone(),
                addons: pricing.addons.clone(),
            }
        } else if let Some(unit) = pricing.unit {
            let Some(amount) = matched_amount.or(pricing.amount) else {
                return Ok(None);
            };
            if invalid_price(amount) {
                return Err(invalid_pinned_pricing());
            }
            PinnedPricingBasis::Units {
                unit,
                amount,
                addons: pricing.addons.clone(),
            }
        } else {
            return Ok(None);
        };
        Ok(Some(Self { currency, basis }))
    }

    pub(crate) fn completion_cost(&self, usage: &AiUsage) -> Option<AiCost> {
        let amount = match &self.basis {
            PinnedPricingBasis::Tokens {
                input_token,
                cache_input_token,
                cache_write_input_token,
                cache_write_1h_input_token,
                audio_input_token,
                image_input_token,
                video_input_token,
                audio_output_token,
                image_output_token,
                video_output_token,
                output_token,
                tiers,
                addons,
            } => {
                let base = TokenRates {
                    input_token: *input_token,
                    cache_input_token: *cache_input_token,
                    cache_write_input_token: *cache_write_input_token,
                    cache_write_1h_input_token: *cache_write_1h_input_token,
                    audio_input_token: *audio_input_token,
                    image_input_token: *image_input_token,
                    video_input_token: *video_input_token,
                    audio_output_token: *audio_output_token,
                    image_output_token: *image_output_token,
                    video_output_token: *video_output_token,
                    output_token: *output_token,
                };
                let resolved = match tiers {
                    Some(tiers) => tier_rates(tiers, &base, usage)?,
                    None => base,
                };
                let mut total = resolved.apply(usage)?;
                for addon in addons.iter().filter(|addon| addon.amount != 0.0) {
                    total += unit_count(addon.unit, usage)? * addon.amount;
                }
                total
            }
            PinnedPricingBasis::Units {
                unit,
                amount,
                addons,
            } => {
                let mut total = unit_count(*unit, usage)? * amount;
                for addon in addons {
                    total += unit_count(addon.unit, usage)? * addon.amount;
                }
                total
            }
        };
        if invalid_price(amount) {
            return None;
        }
        Some(AiCost {
            amount,
            currency: self.currency.clone(),
        })
    }
}

/// Billable units of `unit` in `usage`; `None` when the usage does not report
/// them, which leaves the cost unknown rather than zero.
fn unit_count(unit: PricingUnit, usage: &AiUsage) -> Option<f64> {
    Some(match unit {
        PricingUnit::Request => usage.request_units? as f64,
        PricingUnit::Image => usage.image_units? as f64,
        PricingUnit::AudioSecond => usage.audio_seconds?,
        PricingUnit::VideoSecond => usage.video_seconds?,
        PricingUnit::Character => usage.characters? as f64,
        PricingUnit::ReferenceImage => usage.reference_images? as f64,
        PricingUnit::Second => usage.compute_seconds?,
        PricingUnit::Megapixel => usage.megapixels?,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct TokenRates {
    input_token: Option<f64>,
    cache_input_token: Option<f64>,
    cache_write_input_token: Option<f64>,
    cache_write_1h_input_token: Option<f64>,
    audio_input_token: Option<f64>,
    image_input_token: Option<f64>,
    video_input_token: Option<f64>,
    audio_output_token: Option<f64>,
    image_output_token: Option<f64>,
    video_output_token: Option<f64>,
    output_token: Option<f64>,
}

impl TokenRates {
    fn apply(&self, usage: &AiUsage) -> Option<f64> {
        let input = usage.input_tokens?;
        let output = usage.output_tokens?;
        if usage.reasoning_tokens.is_some_and(|tokens| tokens > output)
            || usage
                .total_tokens
                .is_some_and(|total| input.checked_add(output).is_none_or(|sum| total < sum))
        {
            return None;
        }
        let read = usage.cache_read_input_tokens.unwrap_or(0);
        let write = usage.cache_write_input_tokens.unwrap_or(0);
        let write_1h = usage.cache_write_1h_input_tokens.unwrap_or(0);
        let write_short = write.checked_sub(write_1h)?;
        let audio_in = usage.audio_input_tokens.unwrap_or(0);
        let image_tokens = usage.image_input_tokens.unwrap_or(0);
        if image_tokens > input {
            return None;
        }
        let image_in = self.image_input_token.map_or(0, |_| image_tokens);
        let audio_out = usage.audio_output_tokens.unwrap_or(0);
        let image_out = usage.image_output_tokens.unwrap_or(0);
        // Video tokens are billed apart only by a price that names them;
        // otherwise they stay in the text totals, as before they were metered.
        let video_in = self
            .video_input_token
            .map_or(0, |_| usage.video_input_tokens.unwrap_or(0));
        let video_out = self
            .video_output_token
            .map_or(0, |_| usage.video_output_tokens.unwrap_or(0));
        if read > 0 && (audio_in > 0 || image_in > 0 || video_in > 0) {
            return None;
        }
        let text_in = input
            .checked_sub(read)?
            .checked_sub(write)?
            .checked_sub(audio_in)?
            .checked_sub(image_in)?
            .checked_sub(video_in)?;
        let text_out = output
            .checked_sub(audio_out)?
            .checked_sub(image_out)?
            .checked_sub(video_out)?;
        [
            (text_in, self.input_token),
            // A price without a cache rate charges cache reads as input
            // (design/aicc/aicc_api设计.md §3.4): local engines report a prompt
            // cache hit on nearly every call.
            (read, self.cache_input_token.or(self.input_token)),
            (write_short, self.cache_write_input_token),
            (write_1h, self.cache_write_1h_input_token),
            (text_out, self.output_token),
            (audio_in, self.audio_input_token),
            (image_in, self.image_input_token),
            (audio_out, self.audio_output_token),
            (image_out, self.image_output_token),
            (video_in, self.video_input_token),
            (video_out, self.video_output_token),
        ]
        .into_iter()
        .try_fold(0.0, |total, (tokens, rate)| {
            if tokens == 0 {
                Some(total)
            } else {
                Some(total + tokens as f64 * rate?)
            }
        })
    }

    fn rate_for(&self, dimension: TierDimension) -> Option<f64> {
        match dimension {
            TierDimension::InputTokens
            | TierDimension::TotalTokens
            | TierDimension::ContextTokens => self.input_token,
            TierDimension::OutputTokens => self.output_token,
            TierDimension::RequestUnits | TierDimension::Characters => None,
        }
    }

    fn set_rate_for(&mut self, dimension: TierDimension, rate: f64) {
        match dimension {
            TierDimension::InputTokens
            | TierDimension::TotalTokens
            | TierDimension::ContextTokens => self.input_token = Some(rate),
            TierDimension::OutputTokens => self.output_token = Some(rate),
            TierDimension::RequestUnits | TierDimension::Characters => {}
        }
    }
}

impl PricingTierStep {
    fn resolve(&self, base: TokenRates) -> TokenRates {
        TokenRates {
            input_token: self.input_token.or(base.input_token),
            cache_input_token: self.cache_input_token.or(base.cache_input_token),
            cache_write_input_token: self
                .cache_write_input_token
                .or(base.cache_write_input_token),
            cache_write_1h_input_token: self
                .cache_write_1h_input_token
                .or(base.cache_write_1h_input_token),
            audio_input_token: self.audio_input_token.or(base.audio_input_token),
            image_input_token: self.image_input_token.or(base.image_input_token),
            video_input_token: self.video_input_token.or(base.video_input_token),
            audio_output_token: self.audio_output_token.or(base.audio_output_token),
            image_output_token: self.image_output_token.or(base.image_output_token),
            video_output_token: self.video_output_token.or(base.video_output_token),
            output_token: self.output_token.or(base.output_token),
        }
    }
}

fn tier_quantity(dimension: TierDimension, usage: &AiUsage) -> Option<f64> {
    Some(match dimension {
        TierDimension::InputTokens => usage.input_tokens? as f64,
        TierDimension::OutputTokens => usage.output_tokens? as f64,
        TierDimension::TotalTokens => usage
            .total_tokens
            .or_else(|| usage.input_tokens?.checked_add(usage.output_tokens?))?
            as f64,
        TierDimension::ContextTokens => {
            usage.input_tokens? as f64 + usage.output_tokens.unwrap_or(0) as f64
        }
        TierDimension::RequestUnits => usage.request_units.unwrap_or(1) as f64,
        TierDimension::Characters => usage.characters? as f64,
    })
}

fn tier_rates(tiers: &PricingTiers, base: &TokenRates, usage: &AiUsage) -> Option<TokenRates> {
    let quantity = tier_quantity(tiers.dimension, usage)?;
    let hit = tiers
        .steps
        .iter()
        .find(|step| step.up_to.is_none_or(|bound| quantity < bound as f64))?;
    if tiers.mode == TierMode::Volume {
        return Some(hit.resolve(*base));
    }
    // Graduated: walk the steps and fold them into one equivalent average rate for the
    // tiered dimension. Non-tiered quantities keep the rate of the step the total fell into.
    let hit_rates = hit.resolve(*base);
    let Some(hit_rate) = hit_rates.rate_for(tiers.dimension) else {
        return Some(hit_rates);
    };
    let mut sum = 0.0f64;
    let mut lower = 0.0f64;
    for step in &tiers.steps {
        let upper = step
            .up_to
            .map(|bound| bound as f64)
            .unwrap_or(f64::INFINITY);
        let span = (quantity.min(upper) - lower).max(0.0);
        if span > 0.0 {
            let rate = step
                .resolve(*base)
                .rate_for(tiers.dimension)
                .unwrap_or(hit_rate);
            sum += span * rate;
        }
        lower = upper;
        if quantity <= upper {
            break;
        }
    }
    let mut resolved = hit_rates;
    if quantity > 0.0 {
        resolved.set_rate_for(tiers.dimension, sum / quantity);
    }
    Some(resolved)
}

fn invalid_price(amount: f64) -> bool {
    !amount.is_finite() || amount < 0.0
}

fn invalid_pinned_pricing() -> AiccError {
    aicc_error(
        AiccErrorCode::InternalError,
        "resolved pricing cannot be pinned safely",
        false,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ResumeCredentialKind {
    Bearer,
    NamedHeader,
    FalKey,
    GlmJwt,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ResumeCredential {
    pub reference: String,
    pub kind: ResumeCredentialKind,
    pub header_name: Option<String>,
    pub fingerprint: String,
}

impl std::fmt::Debug for ResumeCredential {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ResumeCredential")
            .field("reference", &"[REFERENCE]")
            .field("kind", &self.kind)
            .field("header_name", &self.header_name)
            .field("fingerprint", &self.fingerprint)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct NativeTaskResumeDescriptor {
    pub base_url: String,
    pub credential: Option<ResumeCredential>,
    pub resource_access_context: ResourceAccessContext,
    pub input_leases: Vec<crate::resource::ResourceLeaseSpec>,
    pub resolved_parameters: BTreeMap<String, Value>,
    pub output_video_seconds: Option<u64>,
    pub request_timeout_ms: u64,
    pub max_poll_duration_ms: u64,
    pub active_poll_elapsed_ms: u64,
    pub max_request_bytes: u64,
    pub max_response_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_fallback: Option<NativeTaskUrlFallback>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct NativeTaskUrlFallback {
    pub method: String,
    pub canonical_params: Value,
    pub target: NativeTaskUrlFallbackTarget,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub(crate) enum NativeTaskUrlFallbackTarget {
    Bytes,
    PublicNamedObject { base_url: String },
}

impl NativeTaskResumeDescriptor {
    fn validate(&self) -> Result<(), AiccError> {
        let base_url = reqwest::Url::parse(&self.base_url).map_err(|_| {
            aicc_error(
                AiccErrorCode::InternalError,
                "native task resume base URL is invalid",
                false,
            )
        })?;
        if !matches!(base_url.scheme(), "http" | "https")
            || base_url.cannot_be_a_base()
            || !base_url.username().is_empty()
            || base_url.password().is_some()
            || self.resource_access_context.tenant_id.trim().is_empty()
            || self.resource_access_context.caller_id.trim().is_empty()
            || self.resource_access_context.request_id.trim().is_empty()
            || self.request_timeout_ms == 0
            || self.max_poll_duration_ms == 0
            || self.active_poll_elapsed_ms > self.max_poll_duration_ms
            || self.max_request_bytes == 0
            || self.max_response_bytes == 0
        {
            return Err(aicc_error(
                AiccErrorCode::InternalError,
                "native task resume context is invalid",
                false,
            ));
        }
        if let Some(credential) = &self.credential {
            if credential.reference.trim().is_empty()
                || credential.fingerprint != credential_reference_fingerprint(&credential.reference)
            {
                return Err(aicc_error(
                    AiccErrorCode::InternalError,
                    "native task resume credential reference is invalid",
                    false,
                ));
            }
            if credential.kind == ResumeCredentialKind::NamedHeader
                && credential.header_name.as_deref().is_none_or(str::is_empty)
            {
                return Err(aicc_error(
                    AiccErrorCode::InternalError,
                    "native task resume named-header credential is incomplete",
                    false,
                ));
            }
        }
        if self.url_fallback.as_ref().is_some_and(|fallback| {
            fallback.method.trim().is_empty() || !fallback.canonical_params.is_object()
        }) {
            return Err(aicc_error(
                AiccErrorCode::InternalError,
                "native task URL fallback context is invalid",
                false,
            ));
        }
        if let Some(NativeTaskUrlFallback {
            target: NativeTaskUrlFallbackTarget::PublicNamedObject { base_url },
            ..
        }) = &self.url_fallback
        {
            let url = reqwest::Url::parse(base_url).map_err(|_| {
                aicc_error(
                    AiccErrorCode::InternalError,
                    "native task public Named Object URL is invalid",
                    false,
                )
            })?;
            if url.scheme() != "https"
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return Err(aicc_error(
                    AiccErrorCode::InternalError,
                    "native task public Named Object URL is invalid",
                    false,
                ));
            }
        }
        Ok(())
    }

    fn remaining_active_poll_duration(&self) -> Duration {
        Duration::from_millis(
            self.max_poll_duration_ms
                .saturating_sub(self.active_poll_elapsed_ms),
        )
    }

    fn record_active_poll_session(&mut self, elapsed_before_session_ms: u64, elapsed: Duration) {
        let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
        self.active_poll_elapsed_ms = elapsed_before_session_ms
            .saturating_add(elapsed_ms)
            .min(self.max_poll_duration_ms);
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ExecutionRecord {
    pub scope: IdempotencyScope,
    pub usage_event_id: String,
    pub trace_id: Option<String>,
    pub user_id: String,
    pub caller_app_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribution: Option<AiccAttribution>,
    /// The charged account as policies see it; `None` for a system principal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal: Option<crate::policy::PolicyPrincipal>,
    pub request_model: String,
    pub body_fingerprint: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub omit_task_input: bool,
    pub task_id: String,
    pub event_ref: String,
    pub state: ExecutionState,
    pub binding: Option<PinnedProviderTask>,
    pub output: Option<ExecutionOutput>,
    pub error: Option<AiccError>,
    pub created_at_ms: u64,
    pub expires_at_ms: u64,
}

impl ExecutionRecord {
    fn owned_by(&self, tenant_id: &str, caller: &AiccAttribution) -> bool {
        self.scope.tenant_id == tenant_id
            && self.user_id == caller.user_id
            && self.caller_app_id == caller.app_id
            && self.attribution.as_ref().is_some_and(|owner| {
                owner.caller == caller.caller
                    && owner.mode == caller.mode
                    && owner.operator_id == caller.operator_id
            })
    }
}

fn llm_log_metadata(record: &ExecutionRecord) -> Value {
    serde_json::json!({
        "task_id": record.task_id,
        "trace_id": record.trace_id,
        "tenant_id": record.scope.tenant_id,
        "caller_app_id": record.caller_app_id,
        "method": record.scope.method,
        "request_model": record.request_model,
        "provider_instance_name": record.binding.as_ref().map(|binding| &binding.provider_instance_name),
        "exact_model": record.binding.as_ref().map(|binding| &binding.exact_model),
        "provider": record.binding.as_ref().map(|binding| &binding.origin_provider),
        "status": record.state,
    })
}

/// The task keeps only the last attempt's error, so this is the only trace of
/// the one a same-model retry replaces. Logged at WARN in production: without
/// the error's message, which may echo user content.
fn log_same_model_retry(
    record: &ExecutionRecord,
    call: &ResolvedProviderCall,
    attempt_id: &str,
    error: &ProtocolError,
    elapsed: Duration,
) {
    log::warn!(
        "aicc.attempt.retry {}",
        serde_json::json!({
            "task_id": record.task_id,
            "trace_id": record.trace_id,
            "attempt_id": attempt_id,
            "provider_instance_name": call.provider_instance_name,
            "exact_model": call.exact_model,
            "error_kind": format!("{:?}", error.kind),
            "http_status": error.http_status,
            "request_id": error.request_id,
            "elapsed_ms": elapsed.as_millis() as u64,
        })
    );
}

fn log_llm_input(record: &ExecutionRecord, call: &ResolvedProviderCall) {
    if call.api_type != ApiType::Llm || !log::log_enabled!(log::Level::Info) {
        return;
    }
    let Ok(request) = call.input.canonical_request.to_params() else {
        return;
    };
    let mut event = llm_log_metadata(record);
    event["provider_instance_name"] = serde_json::json!(call.provider_instance_name);
    event["exact_model"] = serde_json::json!(call.exact_model);
    event["provider"] = serde_json::json!(call.context.state_coordinate.origin_provider);
    // The full request is logged on purpose (every token is paid for);
    // production runs at WARN, development at INFO. `request_bytes` is the
    // serialized size, the number the AICC body limit applies to.
    event["request_bytes"] = serde_json::json!(serde_json::to_vec(&request)
        .map(|v| v.len())
        .unwrap_or(0));
    event["request"] = request;
    log::info!("aicc.llm.input {}", event);
}

#[derive(Debug, Clone)]
pub(crate) enum IdempotencyClaim {
    Created(ExecutionRecord),
    Existing(ExecutionRecord),
    Conflict,
}

#[async_trait]
pub(crate) trait ExecutionStore: Send + Sync {
    async fn claim(&self, initial: ExecutionRecord) -> Result<IdempotencyClaim, AiccError>;
    async fn get_task(&self, task_id: &str) -> Result<Option<ExecutionRecord>, AiccError>;
    async fn set_running(
        &self,
        task_id: &str,
        state: ExecutionState,
        binding: PinnedProviderTask,
    ) -> Result<bool, AiccError>;
    async fn stage_output(&self, task_id: &str, output: ExecutionOutput)
        -> Result<bool, AiccError>;
    async fn try_complete(&self, task_id: &str, output: ExecutionOutput)
        -> Result<bool, AiccError>;
    async fn try_fail(&self, task_id: &str, error: AiccError) -> Result<bool, AiccError>;
    async fn try_cancel(&self, task_id: &str) -> Result<bool, AiccError>;
    /// Non-terminal executions found at startup.
    async fn recoverable(&self) -> Result<Vec<ExecutionRecord>, AiccError>;
    async fn find(&self, scope: &IdempotencyScope) -> Result<Option<ExecutionRecord>, AiccError>;
}

#[derive(Debug, Clone)]
pub(crate) struct TaskSpec {
    pub tenant_id: String,
    pub creator: ActorRef,
    pub method: String,
    pub trace_id: Option<String>,
    pub idempotency_key: String,
    pub parent_id: Option<String>,
    pub input: TaskRequestView,
}

fn task_actor(
    user_id: &str,
    attribution: Option<&AiccAttribution>,
    caller_app_id: Option<&str>,
) -> Result<ActorRef, AiccError> {
    let target = attribution
        .map(|value| value.caller.as_str())
        .or(caller_app_id)
        .and_then(|key| AuthTarget::from_canonical_key(key).ok())
        .ok_or_else(|| {
            aicc_error(
                AiccErrorCode::InternalError,
                "task caller identity is unavailable",
                false,
            )
        })?;
    Ok(ActorRef::from_auth_target(user_id, &target))
}

/// What of the canonical request goes into the TaskMgr task input.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TaskRequestView {
    /// The request itself, stored verbatim (`input.request.request`).
    Inline(Value),
    Summary(Value),
    Sensitive {
        bytes: usize,
        fingerprint: String,
    },
}

fn contains_inline_or_url_resource(value: &Value) -> bool {
    match value {
        Value::Object(fields) => {
            let resource = match fields.get("kind").and_then(Value::as_str) {
                Some("base64") => {
                    fields.get("data_base64").is_some_and(Value::is_string)
                        && fields.get("mime").is_some_and(Value::is_string)
                }
                Some("url") => fields.get("url").is_some_and(Value::is_string),
                _ => false,
            };
            resource || fields.values().any(contains_inline_or_url_resource)
        }
        Value::Array(items) => items.iter().any(contains_inline_or_url_resource),
        _ => false,
    }
}

/// Decides between storing the request verbatim and storing a summary. Pure
/// and deterministic for a given request so the TaskMgr idempotent replay
/// (`input_digest`) and the engine's own `body_fingerprint` keep agreeing.
pub(crate) fn task_request_view(input: Value, fingerprint: &str) -> TaskRequestView {
    let bytes = serde_json::to_vec(&input).map(|v| v.len()).unwrap_or(usize::MAX);
    if input.pointer("/task_options/omit_input").and_then(Value::as_bool) == Some(true)
        || contains_inline_or_url_resource(&input)
    {
        return TaskRequestView::Sensitive {
            bytes,
            fingerprint: fingerprint.to_owned(),
        };
    }
    // Narration for a personal voice stays out of the shared task record.
    if input
        .pointer("/voice/voice_ref")
        .is_some_and(|value| !value.is_null())
    {
        let mut withheld = input;
        if let Some(text) = withheld.get_mut("text") {
            let chars = text.as_str().map(|text| text.chars().count()).unwrap_or(0);
            *text = Value::String(format!("<{chars} characters withheld>"));
        }
        return TaskRequestView::Summary(task_request_summary(&withheld, bytes, fingerprint));
    }
    if bytes <= MAX_TASK_REQUEST_INLINE_BYTES {
        return TaskRequestView::Inline(input);
    }
    TaskRequestView::Summary(task_request_summary(&input, bytes, fingerprint))
}

fn task_request_summary(input: &Value, bytes: usize, fingerprint: &str) -> Value {
    let mut by_role: BTreeMap<String, u64> = BTreeMap::new();
    let messages = input
        .get("messages")
        .and_then(Value::as_array)
        .map(|messages| {
            for message in messages {
                let role = message
                    .get("role")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_string();
                *by_role.entry(role).or_insert(0) += 1;
            }
            messages.len()
        })
        .unwrap_or(0);
    let tools: Vec<Value> = input
        .get("tools")
        .and_then(Value::as_array)
        .map(|tools| {
            tools
                .iter()
                .filter_map(|tool| {
                    tool.get("name")
                        .or_else(|| tool.pointer("/function/name"))
                        .and_then(Value::as_str)
                        .map(|name| Value::String(name.to_string()))
                })
                .collect()
        })
        .unwrap_or_default();
    let mut params = Map::new();
    if let Value::Object(object) = input {
        for (key, value) in object {
            if matches!(key.as_str(), "messages" | "tools") {
                continue;
            }
            match value {
                Value::Null | Value::Bool(_) | Value::Number(_) => {
                    params.insert(key.clone(), value.clone());
                }
                Value::String(text) if text.len() <= 256 => {
                    params.insert(key.clone(), value.clone());
                }
                Value::String(text) => {
                    params.insert(key.clone(), Value::String(format!("<{} bytes>", text.len())));
                }
                Value::Array(items) => {
                    params.insert(key.clone(), Value::String(format!("<array of {}>", items.len())));
                }
                Value::Object(fields) => {
                    params.insert(
                        key.clone(),
                        Value::String(format!("<object with {} keys>", fields.len())),
                    );
                }
            }
        }
    }
    let provider_state_bytes: usize = input
        .get("messages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|message| message.get("content").and_then(Value::as_array))
        .flatten()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("provider_state"))
        .filter_map(|block| serde_json::to_vec(block).ok())
        .map(|serialized| serialized.len())
        .sum();
    serde_json::json!({
        "bytes": bytes,
        "fingerprint": fingerprint,
        "messages": { "count": messages, "by_role": by_role },
        "tools": tools,
        "params": params,
        "provider_state_bytes": provider_state_bytes,
    })
}

#[derive(Debug, Clone)]
pub(crate) struct TaskBinding {
    pub task_id: String,
    pub event_ref: String,
}

#[async_trait]
pub(crate) trait TaskManagerPort: Send + Sync {
    async fn ensure_task(&self, spec: TaskSpec) -> Result<TaskBinding, AiccError>;
    async fn report_state(
        &self,
        task_id: &str,
        state: ExecutionState,
        data: Value,
    ) -> Result<(), AiccError>;
    async fn commit_result(&self, task_id: &str, output: &ExecutionOutput)
        -> Result<(), AiccError>;
    async fn fail_task(&self, task_id: &str, error: &AiccError) -> Result<(), AiccError>;
    async fn cancel_task(&self, task_id: &str, controller: ActorRef) -> Result<(), AiccError>;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct UsageCompletion {
    pub event_id: String,
    pub tenant_id: String,
    pub user_id: String,
    pub caller_app_id: Option<String>,
    pub task_id: String,
    pub trace_id: Option<String>,
    pub idempotency_key: String,
    pub method: String,
    pub capability: String,
    pub request_model: String,
    pub provider_instance_name: String,
    pub provider_model: String,
    pub usage: AiUsage,
    pub finance_snapshot: Option<AiCost>,
    /// Where the Provider price of `finance_snapshot` came from, when it was
    /// computed from a pinned price rather than reported by the Provider.
    pub pricing_origin: Option<crate::call::PricingOrigin>,
    pub operator_id: Option<String>,
    pub attribution: Option<AiccAttribution>,
    /// Credit charged for this usage and how; `None` for a system principal.
    pub credit: Option<(i64, buckyos_api::CreditChargeStatus)>,
    /// The charged user's `type:*` / `group:*` at admission.
    pub subjects: Vec<String>,
    pub completed_at_ms: i64,
    pub fallback_from: Option<String>,
}

#[async_trait]
pub(crate) trait UsageCompletionPort: Send + Sync {
    async fn reported_usage(
        &self,
        event_id: &str,
        task_id: &str,
    ) -> Result<Option<AiUsage>, AiccError>;
    async fn write_once(&self, completion: UsageCompletion) -> Result<(), AiccError>;
}

/// How an upstream attempt ended, for its Credit charge.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum AttemptSettlement {
    /// The Provider reported this usage; the Provider cost of it, if known.
    Usage(AiUsage, ApiType, Option<AiCost>),
    /// The Provider never accepted the attempt.
    Released,
    /// The attempt may have consumed something that was not reported.
    Unknown,
}

/// Credit charged for one attempt.
pub(crate) type SettledCharge = (i64, buckyos_api::CreditChargeStatus);

/// User policy admission of each upstream attempt
/// (design/aicc/aicc_user_policy.md §4).
#[async_trait]
pub(crate) trait AdmissionPort: Send + Sync {
    /// Check visibility, price, limits and balance without writing anything,
    /// or refuse with a policy error. `Ok(None)` for a caller policies do not
    /// apply to (a system principal).
    async fn admit(
        &self,
        record: &ExecutionRecord,
        call: &ResolvedProviderCall,
        attempt_id: &str,
    ) -> Result<Option<crate::policy::ChargePlan>, AiccError>;

    /// Charge an attempt; repeating it changes nothing, except that a charge
    /// left with an unknown usage is completed once.
    async fn settle(
        &self,
        plan: &crate::policy::ChargePlan,
        settlement: AttemptSettlement,
    ) -> Option<SettledCharge>;
}

#[derive(Debug)]
pub(crate) struct ProviderStartFailure {
    pub error: ProtocolError,
    pub provider_accepted: bool,
    pub retryable: bool,
    pub retry_same_model: bool,
}

impl ProviderStartFailure {
    pub(crate) fn before_accept(error: ProtocolError, retryable: bool) -> Self {
        Self {
            error,
            provider_accepted: false,
            retryable,
            retry_same_model: retryable,
        }
    }

    pub(crate) fn after_accept(error: ProtocolError) -> Self {
        let retryable = error.allows_model_failover();
        let retry_same_model = error.retry_same_model();
        Self {
            error,
            provider_accepted: true,
            retryable,
            retry_same_model,
        }
    }

    /// A video job the Provider accepted may already be generating and
    /// billed, so it is neither repeated nor moved to another Provider, even
    /// when the error would allow that for other APIs. The same holds for any
    /// attempt that reported usage before it failed.
    fn for_api(mut self, api_type: ApiType) -> Self {
        if self.provider_accepted
            && (self.error.usage.is_some()
                || matches!(
                    api_type,
                    ApiType::VideoGenerate
                        | ApiType::VideoEdit
                        | ApiType::VideoExtend
                        | ApiType::VideoUpscale
                ))
        {
            self.retryable = false;
            self.retry_same_model = false;
        }
        self
    }

    /// A native submit whose outcome is unknown (no response, or a success
    /// response that could not be read): the Provider may hold a billed task,
    /// so it is neither resubmitted nor failed over.
    pub(crate) fn native_submit_unknown(error: ProtocolError) -> Self {
        Self {
            error,
            provider_accepted: true,
            retryable: false,
            retry_same_model: false,
        }
    }

    /// A native submit the Provider answered with an error status: no task
    /// exists, so the usual retry and failover policy applies.
    pub(crate) fn native_submit_rejected(error: ProtocolError) -> Self {
        let retryable = error.allows_model_failover();
        let retry_same_model = error.retry_same_model();
        Self {
            error,
            provider_accepted: false,
            retryable,
            retry_same_model,
        }
    }
}

#[derive(Debug)]
pub(crate) enum NativeTaskPoll {
    Pending(NativeTaskState, Option<Value>, Option<Duration>),
    Rebound(NativeTaskHandle, NativeTaskResumeDescriptor),
    Complete(ProtocolOutput),
    Failed(ProtocolError),
}

#[derive(Debug)]
pub(crate) enum ProviderExecution {
    Immediate(ProtocolOutput),
    Stream(ProtocolStream),
    NativeTask {
        handle: NativeTaskHandle,
        resume: NativeTaskResumeDescriptor,
    },
}

#[async_trait]
pub(crate) trait ProviderExecutionPort: Send + Sync {
    async fn start(
        &self,
        runtime_generation: u64,
        call: &ResolvedProviderCall,
        cancellation: Cancellation,
    ) -> Result<ProviderExecution, ProviderStartFailure>;

    async fn poll_native(
        &self,
        binding: &PinnedProviderTask,
        cancellation: Cancellation,
    ) -> Result<NativeTaskPoll, NativeTaskResumeError>;

    async fn cancel_native(
        &self,
        binding: &PinnedProviderTask,
    ) -> Result<bool, NativeTaskResumeError>;

    /// Stop renewal when execution no longer tracks an upstream task. Unknown
    /// outcomes retain the bounded TTL because the provider may still read input.
    async fn release_native_inputs(&self, _binding: &PinnedProviderTask, _outcome_unknown: bool) {}

    fn completion_cost(
        &self,
        binding: &PinnedProviderTask,
        output: &ProtocolOutput,
    ) -> Option<AiCost> {
        binding.completion_cost(output.usage.as_ref()?)
    }
}

pub(crate) struct ExecutionRequest {
    pub tenant_id: String,
    pub user_id: String,
    pub caller_app_id: Option<String>,
    pub attribution: Option<AiccAttribution>,
    pub principal: Option<crate::policy::PolicyPrincipal>,
    pub trace_id: Option<String>,
    pub request_model: String,
    pub idempotency_key: String,
    pub canonical_body: Value,
    pub parent_task_id: Option<String>,
    pub runtime_generation: u64,
    pub primary: ResolvedProviderCall,
    /// The usecase's "when unavailable" policy; asked at most once.
    pub fallback: Option<Arc<dyn UnavailableFallback>>,
    pub now_ms: u64,
    pub idempotency_window_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ExecutionReceipt {
    pub task_id: String,
    pub event_ref: String,
    pub state: ExecutionState,
    pub output: Option<ExecutionOutput>,
    pub error: Option<AiccError>,
    pub provider_task_ref: Option<String>,
    #[serde(skip)]
    pub initial_poll_after: Option<Duration>,
}

impl From<ExecutionRecord> for ExecutionReceipt {
    fn from(record: ExecutionRecord) -> Self {
        Self {
            task_id: record.task_id,
            event_ref: record.event_ref,
            state: record.state,
            output: record.output,
            error: record.error,
            provider_task_ref: record.binding.and_then(|binding| binding.remote_task_id),
            initial_poll_after: None,
        }
    }
}

struct ActiveExecution {
    cancel: CancelHandle,
    mode: crate::protocol::ExecutionMode,
}

enum AttemptFailure {
    /// The user policy refused the attempt before any upstream call.
    Admission(AiccError),
    Provider(ProviderStartFailure),
}

/// The usecase's "when unavailable" policy, asked by the engine when the
/// selected model failed in a way that lets it take over
/// (design/aicc/aicc_router.md §9.2–§9.3).
#[async_trait]
pub(crate) trait UnavailableFallback: Send + Sync {
    /// The backup call for `failed`, ready to execute; `Ok(None)` when the
    /// policy has no model.
    async fn backup(
        &self,
        failed: &ResolvedProviderCall,
        reason: &str,
    ) -> Result<Option<ResolvedProviderCall>, AiccError>;
}

/// Why a failure lets the usecase's policy switch models, or `None`: only
/// a Provider that stayed unavailable after the same-model retries, a model
/// that is gone, upstream quota that is exhausted. A bad request,
/// authentication, a conflict, a cancellation, a failure that consumed usage
/// and one after an asynchronous task was accepted never switch.
pub(crate) fn unavailable_trigger(failure: &ProviderStartFailure) -> Option<&'static str> {
    let error = &failure.error;
    if error.usage.is_some() || error.kind == ProtocolErrorKind::Cancelled {
        return None;
    }
    // A model that is gone switches even when the attempt itself is not
    // retryable, unless the Provider accepted work it may still bill.
    if error.is_model_unavailable() && (failure.retryable || !failure.provider_accepted) {
        return Some("model_unavailable");
    }
    if !failure.retryable {
        return None;
    }
    if matches!(error.http_status, Some(400 | 401 | 403 | 409)) {
        return None;
    }
    if error.http_status == Some(402) || error.is_account_exhausted() {
        Some("upstream_quota_exhausted")
    } else if error.kind == ProtocolErrorKind::Timeout {
        Some("timeout")
    } else {
        Some("provider_unavailable")
    }
}

/// The error of a request whose backup also failed: both causes.
/// A Provider's failure as the caller sees it: the instance that answered
/// is named in the message and in `details.provider_instance_name`.
fn provider_failure(error: ProtocolError, provider_instance_name: &str) -> AiccError {
    let mut error = AiccError::from(error);
    error.message = format!("provider {provider_instance_name}: {}", error.message);
    let mut details = match error.details.take() {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    details.insert(
        "provider_instance_name".into(),
        Value::String(provider_instance_name.to_owned()),
    );
    error.details = Some(Value::Object(details));
    error
}

pub(crate) fn with_original_failure(
    original: Option<(String, AiccError)>,
    mut error: AiccError,
    backup_model: &str,
) -> AiccError {
    let Some((original_model, original)) = original else {
        return error;
    };
    let details = serde_json::json!({
        "fallback": {
            "from": {"exact_model": original_model, "code": original.code, "message": original.message},
            "to": {"exact_model": backup_model, "code": error.code, "message": error.message},
        }
    });
    error.message = format!(
        "{original_model} failed: {}; fallback {backup_model} failed: {}",
        original.message, error.message
    );
    error.details = Some(match error.details.take() {
        Some(Value::Object(mut map)) => {
            map.insert("fallback".into(), details["fallback"].clone());
            Value::Object(map)
        }
        _ => details,
    });
    error
}

#[derive(Clone)]
pub(crate) struct ExecutionEngine {
    store: Arc<dyn ExecutionStore>,
    tasks: Arc<dyn TaskManagerPort>,
    providers: Arc<dyn ProviderExecutionPort>,
    usage: Arc<dyn UsageCompletionPort>,
    admission: Option<Arc<dyn AdmissionPort>>,
    active: Arc<Mutex<BTreeMap<String, ActiveExecution>>>,
}

struct ExecutionLease {
    engine: ExecutionEngine,
    task_id: String,
    terminal_error: Option<AiccError>,
}

impl Drop for ExecutionLease {
    fn drop(&mut self) {
        if self
            .engine
            .active
            .lock()
            .expect("active execution lock")
            .remove(&self.task_id)
            .is_none()
        {
            return;
        }
        let engine = self.engine.clone();
        let task_id = self.task_id.clone();
        let terminal_error = self.terminal_error.clone();
        tokio::spawn(async move {
            let mut delay = Duration::from_millis(100);
            if let Some(error) = terminal_error {
                loop {
                    tokio::time::sleep(delay).await;
                    match engine.finish_failure(&task_id, error.clone()).await {
                        Err(error) if error.retriable => {
                            delay = (delay * 2).min(Duration::from_secs(3));
                        }
                        result => {
                            if let Err(error) = result {
                                log::error!(
                                    "interrupted execution finalization failed: task_id={} error={}",
                                    task_id,
                                    error
                                );
                            }
                            return;
                        }
                    }
                }
            }
            let record = loop {
                tokio::time::sleep(delay).await;
                match engine.store.get_task(&task_id).await {
                    Err(error) if error.retriable => {
                        delay = (delay * 2).min(Duration::from_secs(3));
                    }
                    result => break result,
                }
            };
            let result = match record {
                Ok(Some(record)) if record.state.is_terminal() => return,
                Ok(Some(record)) if record.output.is_some()
                    || record.binding.as_ref().is_some_and(|binding| binding.remote_task_id.is_some()) => {
                    engine.drive_native(&task_id).await.map(|_| ())
                }
                Ok(Some(_)) => engine.finish_failure(&task_id, aicc_error(AiccErrorCode::ProviderError,
                    "inference connection ended before Provider completion; upstream outcome is unknown", false)).await.map(|_| ()),
                Ok(None) => return,
                Err(error) => Err(error),
            };
            if let Err(error) = result {
                log::error!(
                    "interrupted execution recovery failed: task_id={} error={}",
                    task_id,
                    error
                );
            }
        });
    }
}

impl ExecutionEngine {
    pub(crate) fn new(
        store: Arc<dyn ExecutionStore>,
        tasks: Arc<dyn TaskManagerPort>,
        providers: Arc<dyn ProviderExecutionPort>,
        usage: Arc<dyn UsageCompletionPort>,
    ) -> Self {
        Self {
            store,
            tasks,
            providers,
            usage,
            admission: None,
            active: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    pub(crate) fn with_admission(mut self, admission: Arc<dyn AdmissionPort>) -> Self {
        self.admission = Some(admission);
        self
    }

    async fn admit(
        &self,
        record: &ExecutionRecord,
        call: &ResolvedProviderCall,
        attempt_id: &str,
    ) -> Result<Option<crate::policy::ChargePlan>, AiccError> {
        match &self.admission {
            Some(admission) => admission.admit(record, call, attempt_id).await,
            None => Ok(None),
        }
    }

    async fn settle(
        &self,
        plan: Option<&crate::policy::ChargePlan>,
        settlement: AttemptSettlement,
    ) -> Option<SettledCharge> {
        let (Some(admission), Some(plan)) = (&self.admission, plan) else {
            return None;
        };
        admission.settle(plan, settlement).await
    }

    /// The task an earlier call with the same idempotency key started, with
    /// the exact model it is bound to. A retry returns it before routing, so
    /// a route that would now pick another model (or none) and material
    /// preparation are not repeated.
    pub(crate) async fn replay(
        &self,
        tenant_id: &str,
        caller: &AiccAttribution,
        method: &str,
        idempotency_key: &str,
        canonical_body: &Value,
    ) -> Result<Option<(ExecutionReceipt, Option<String>)>, AiccError> {
        let scope = IdempotencyScope::new(tenant_id, method, idempotency_key)?;
        let Some(record) = self.store.find(&scope).await? else {
            return Ok(None);
        };
        if !record.owned_by(tenant_id, caller)
            || record.body_fingerprint != canonical_body_fingerprint(canonical_body)?
        {
            return Err(idempotency_conflict());
        }
        let exact_model = record
            .binding
            .as_ref()
            .map(|binding| binding.exact_model.clone());
        Ok(Some((record.into(), exact_model)))
    }

    pub(crate) async fn execute(
        &self,
        request: ExecutionRequest,
    ) -> Result<ExecutionReceipt, AiccError> {
        let scope = IdempotencyScope::new(
            request.tenant_id.clone(),
            request.primary.method.clone(),
            request.idempotency_key.clone(),
        )?;
        if request.primary.method != request.primary.input.canonical_request.method() {
            return Err(aicc_error(
                AiccErrorCode::InvalidRequest,
                "resolved call method differs from canonical request",
                false,
            ));
        }
        if request.user_id.trim().is_empty() {
            return Err(aicc_error(
                AiccErrorCode::InvalidRequest,
                "execution user ID must not be empty",
                false,
            ));
        }
        if request.request_model.trim().is_empty() {
            return Err(aicc_error(
                AiccErrorCode::InvalidRequest,
                "execution request model must not be empty",
                false,
            ));
        }
        if request
            .trace_id
            .as_deref()
            .is_some_and(|trace_id| trace_id.trim().is_empty())
        {
            return Err(aicc_error(
                AiccErrorCode::InvalidRequest,
                "execution trace ID must not be empty",
                false,
            ));
        }
        let fingerprint = canonical_body_fingerprint(&request.canonical_body)?;
        let window = request
            .idempotency_window_ms
            .unwrap_or(DEFAULT_IDEMPOTENCY_WINDOW_MS);
        if window < DEFAULT_IDEMPOTENCY_WINDOW_MS {
            return Err(aicc_error(
                AiccErrorCode::InvalidRequest,
                "idempotency window must not be shorter than 24 hours",
                false,
            ));
        }
        let input = task_request_view(request.canonical_body, &fingerprint);
        let omit_task_input = matches!(input, TaskRequestView::Sensitive { .. });
        let task = self
            .tasks
            .ensure_task(TaskSpec {
                tenant_id: request.tenant_id.clone(),
                creator: task_actor(
                    &request.user_id,
                    request.attribution.as_ref(),
                    request.caller_app_id.as_deref(),
                )?,
                method: request.primary.method.clone(),
                trace_id: request.trace_id.clone(),
                idempotency_key: request.idempotency_key.clone(),
                parent_id: request.parent_task_id,
                input,
            })
            .await?;
        let initial = ExecutionRecord {
            scope,
            usage_event_id: usage_event_id(&task.task_id),
            trace_id: request.trace_id,
            user_id: request.user_id,
            caller_app_id: request.caller_app_id,
            attribution: request.attribution,
            principal: request.principal,
            request_model: request.request_model,
            body_fingerprint: fingerprint,
            omit_task_input,
            task_id: task.task_id,
            event_ref: task.event_ref,
            state: ExecutionState::Submitted,
            binding: None,
            output: None,
            error: None,
            created_at_ms: request.now_ms,
            expires_at_ms: request.now_ms.saturating_add(window),
        };
        let owner = initial.attribution.clone();
        let record = match self.store.claim(initial).await? {
            IdempotencyClaim::Existing(record) => {
                if !owner
                    .as_ref()
                    .is_some_and(|caller| record.owned_by(&request.tenant_id, caller))
                {
                    return Err(idempotency_conflict());
                }
                return Ok(record.into());
            }
            IdempotencyClaim::Conflict => return Err(idempotency_conflict()),
            IdempotencyClaim::Created(record) => record,
        };

        let (cancel, cancellation) = cancellation_pair();
        self.active
            .lock()
            .expect("active execution lock")
            .insert(record.task_id.clone(), ActiveExecution {
                cancel,
                mode: request.primary.execution_mode,
            },
        );
        let _lease = ExecutionLease {
            engine: self.clone(),
            task_id: record.task_id.clone(),
            terminal_error: None,
        };
        log_llm_input(&record, &request.primary);
        if let Err(error) = self
            .tasks
            .report_state(
                &record.task_id,
                ExecutionState::Submitted,
                json_state("submitted", None, record.trace_id.as_deref()),
            )
            .await
        {
            if cancellation.is_cancelled() {
                return self.current_receipt(&record.task_id).await;
            }
            return Err(error);
        }

        let api_type = request.primary.api_type;
        let mut current = request.primary;
        let mut index = 0usize;
        let mut original_failure: Option<(String, AiccError)> = None;
        loop {
            if cancellation.is_cancelled() {
                self.remove_active(&record.task_id);
                return self.current_receipt(&record.task_id).await;
            }
            if current.method != record.scope.method || current.api_type != api_type {
                return self
                    .finish_failure(
                        &record.task_id,
                        aicc_error(
                            AiccErrorCode::InternalError,
                            "fallback call changes method or API type",
                            false,
                        ),
                    )
                    .await;
            }
            let call = &current;
            let mut binding = match PinnedProviderTask::from_call(request.runtime_generation, call)
            {
                Ok(binding) => binding,
                Err(error) => return self.finish_failure(&record.task_id, error).await,
            };
            let mut same_model_attempt = 0;
            let mut started_charge = None;
            let mut started_subjects = Vec::new();
            let execution = loop {
                same_model_attempt += 1;
                let attempt_id = format!("{}:{index}:{same_model_attempt}", record.task_id);
                let charge = match self.admit(&record, call, &attempt_id).await {
                    Ok(charge) => charge,
                    Err(error) => break Err(AttemptFailure::Admission(error)),
                };
                if cancellation.is_cancelled() {
                    self.settle(charge.as_ref(), AttemptSettlement::Released)
                        .await;
                    return self.current_receipt(&record.task_id).await;
                }
                // Another AICC as Provider: the attempt is its idempotency key,
                // so a resend of this attempt is not executed (or charged) twice.
                let keyed;
                let attempt_call = if call.protocol_adapter_id == crate::protocol::AICC_KRPC_ADAPTER_ID {
                    let mut with_key = call.clone();
                    with_key.input.resolved_parameters.insert(
                        crate::protocol::AICC_ATTEMPT_KEY_PARAMETER.to_owned(),
                        Value::String(attempt_id.clone()),
                    );
                    keyed = with_key;
                    &keyed
                } else {
                    call
                };
                let attempt_started = Instant::now();
                let started = self
                    .providers
                    .start(request.runtime_generation, attempt_call, cancellation.clone())
                    .await
                    .map_err(|failure| failure.for_api(call.api_type));
                let attempt_elapsed = attempt_started.elapsed();
                if let Err(failure) = &started {
                    // A failed attempt that reported usage already consumed
                    // tokens, seconds, or money, so it is settled against what
                    // the Provider said instead of being written off.
                    started_charge = self
                        .settle(
                            charge.as_ref(),
                            match (&failure.error.usage, failure.provider_accepted) {
                                (Some(usage), _) => AttemptSettlement::Usage(
                                    usage.clone(),
                                    call.api_type,
                                    binding.completion_cost(usage),
                                ),
                                (None, true) => AttemptSettlement::Unknown,
                                (None, false) => AttemptSettlement::Released,
                            },
                        )
                        .await;
                    started_subjects = charge
                        .as_ref()
                        .map(|charge| charge.subjects.clone())
                        .unwrap_or_default();
                    if cancellation.is_cancelled() && failure.error.usage.is_none() {
                        return self.current_receipt(&record.task_id).await;
                    }
                }
                match started {
                    Ok(execution) => {
                        binding.charge = charge;
                        break Ok(execution);
                    }
                    Err(failure)
                        if failure.retry_same_model
                            && same_model_attempt < MAX_SAME_MODEL_ATTEMPTS =>
                    {
                        log_same_model_retry(
                            &record,
                            call,
                            &attempt_id,
                            &failure.error,
                            attempt_elapsed,
                        );
                        self.tasks
                            .report_state(
                                &record.task_id,
                                ExecutionState::Submitted,
                                json_state(
                                    "same_model_retry",
                                    Some(Value::String(call.exact_model.clone())),
                                    record.trace_id.as_deref(),
                                ),
                            )
                            .await?;
                        let delay = failure
                            .error
                            .retry_after
                            .unwrap_or(DEFAULT_SAME_MODEL_RETRY_DELAY)
                            .min(MAX_SAME_MODEL_RETRY_DELAY);
                        tokio::select! {
                            _ = cancellation.cancelled() => {
                                return self.current_receipt(&record.task_id).await;
                            }
                            _ = tokio::time::sleep(delay) => {}
                        }
                    }
                    Err(failure) => break Err(AttemptFailure::Provider(failure)),
                }
            };
            match execution {
                Ok(execution) => match execution {
                    ProviderExecution::Immediate(output) => {
                        let publish_output = self
                            .store
                            .set_running(&record.task_id, ExecutionState::Running, binding.clone())
                            .await?;
                        return self
                            .finish_success(
                                &record.task_id,
                                &record.scope,
                                binding,
                                output,
                                publish_output,
                            )
                            .await;
                    }
                    ProviderExecution::Stream(stream) => {
                        if !self
                            .store
                            .set_running(&record.task_id, ExecutionState::Running, binding.clone())
                            .await?
                        {
                            self.settle(
                                binding.charge.as_ref(),
                                AttemptSettlement::Unknown,
                            )
                            .await;
                            self.remove_active(&record.task_id);
                            return self.current_receipt(&record.task_id).await;
                        }
                        self.tasks
                            .report_state(
                                &record.task_id,
                                ExecutionState::Running,
                                json_state("running", None, record.trace_id.as_deref()),
                            )
                            .await?;
                        return self
                            .consume_stream(
                                &record,
                                binding,
                                stream,
                                cancellation.clone(),
                            )
                            .await;
                    }
                    ProviderExecution::NativeTask { handle, resume } => {
                        binding.remote_task_id = Some(handle.remote_task_id.clone());
                        if let Err(error) = resume.validate() {
                            self.providers.release_native_inputs(&binding, true).await;
                            return self.finish_failure(&record.task_id, error).await;
                        }
                        binding.result_artifacts = handle.result_artifacts.clone();
                        binding.cancel_supported = handle.cancel_supported;
                        binding.resume = Some(resume);
                        let state = ExecutionState::from(handle.state);
                        let running = match self.store.set_running(&record.task_id, state, binding.clone()).await {
                            Ok(running) => running,
                            Err(error) => {
                                self.providers.release_native_inputs(&binding, true).await;
                                return Err(error);
                            }
                        };
                        if !running {
                            if binding.cancel_supported {
                                let _ = self.providers.cancel_native(&binding).await;
                            }
                            self.providers.release_native_inputs(&binding, true).await;
                            self.settle(
                                binding.charge.as_ref(),
                                AttemptSettlement::Unknown,
                            )
                            .await;
                            self.remove_active(&record.task_id);
                            return self.current_receipt(&record.task_id).await;
                        }
                        if let Err(error) = self.tasks
                            .report_state(
                                &record.task_id,
                                state,
                                json_state(
                                    "provider_task_started",
                                    None,
                                    record.trace_id.as_deref(),
                                ),
                            )
                            .await {
                                self.providers.release_native_inputs(&binding, true).await;
                                return Err(error);
                            }
                        self.remove_active(&record.task_id);
                        let mut receipt = self.current_receipt(&record.task_id).await?;
                        receipt.initial_poll_after = handle.poll_after;
                        return Ok(receipt);
                    }
                },
                Err(AttemptFailure::Admission(error)) => {
                    if index == 0 {
                        if let Some(next) = self
                            .switch_to_backup(&record, request.fallback.as_ref(), call, "quota_denied")
                            .await?
                        {
                            original_failure = Some((call.exact_model.clone(), error));
                            current = next;
                            index = 1;
                            continue;
                        }
                    }
                    let error = with_original_failure(original_failure, error, &call.exact_model);
                    return self.finish_failure(&record.task_id, error).await;
                }
                Err(AttemptFailure::Provider(failure)) => {
                    let trigger = unavailable_trigger(&failure);
                    let consumed = failure.error.usage.clone();
                    let mut error = provider_failure(failure.error, &call.provider_instance_name);
                    if failure.provider_accepted {
                        error.code = AiccErrorCode::ProviderError;
                    }
                    if let (0, Some(reason)) = (index, trigger) {
                        if let Some(next) = self
                            .switch_to_backup(&record, request.fallback.as_ref(), call, reason)
                            .await?
                        {
                            original_failure = Some((call.exact_model.clone(), error));
                            current = next;
                            index = 1;
                            continue;
                        }
                    }
                    let error = with_original_failure(original_failure, error, &call.exact_model);
                    if let Some(usage) = consumed {
                        return self
                            .finish_failure_with_usage(
                                &record.task_id,
                                &record.scope,
                                &binding,
                                error,
                                usage,
                                (started_charge, started_subjects),
                            )
                            .await;
                    }
                    return self.finish_failure(&record.task_id, error).await;
                }
            }
        }
    }

    /// Ask the usecase's policy for a backup after `failed` failed. A
    /// policy that cannot produce one keeps the original error.
    async fn switch_to_backup(
        &self,
        record: &ExecutionRecord,
        fallback: Option<&Arc<dyn UnavailableFallback>>,
        failed: &ResolvedProviderCall,
        reason: &str,
    ) -> Result<Option<ResolvedProviderCall>, AiccError> {
        let Some(fallback) = fallback else {
            return Ok(None);
        };
        let next = match fallback.backup(failed, reason).await {
            Ok(next) => next,
            Err(error) => {
                log::warn!(
                    "unavailable_fallback_failed: task_id={} exact_model={} error={}",
                    record.task_id,
                    failed.exact_model,
                    error
                );
                None
            }
        };
        if let Some(next) = &next {
            self.tasks
                .report_state(
                    &record.task_id,
                    ExecutionState::Submitted,
                    json_state(
                        "unavailable_fallback",
                        Some(serde_json::json!({
                            "from": failed.exact_model,
                            "to": next.exact_model,
                            "reason": reason,
                        })),
                        record.trace_id.as_deref(),
                    ),
                )
                .await?;
        }
        Ok(next)
    }

    pub(crate) async fn drive_native(&self, task_id: &str) -> Result<ExecutionReceipt, AiccError> {
        self.drive_native_after(task_id, None).await
    }

    pub(crate) async fn drive_native_after(
        &self,
        task_id: &str,
        initial_poll_after: Option<Duration>,
    ) -> Result<ExecutionReceipt, AiccError> {
        let (cancel, cancellation) = cancellation_pair();
        let already_active = {
            let mut active = self.active.lock().expect("active execution lock");
            if active.contains_key(task_id) {
                true
            } else {
                active.insert(
                    task_id.to_string(),
                    ActiveExecution {
                        cancel,
                        mode: crate::protocol::ExecutionMode::NativeTask,
                    },
                );
                false
            }
        };
        if already_active {
            return self.current_receipt(task_id).await;
        }
        let mut lease = ExecutionLease {
            engine: self.clone(),
            task_id: task_id.to_string(),
            terminal_error: None,
        };
        let result = async {
            let record = self.store.get_task(task_id).await?.ok_or_else(|| {
                aicc_error(
                    AiccErrorCode::InvalidRequest,
                    "task binding not found",
                    false,
                )
            })?;
            if record.state.is_terminal() {
                return Ok(record.into());
            }
            if let Some(output) = record.output.clone() {
                return self.commit_staged_success(task_id, output).await;
            }
            let Some(mut binding) = record.binding.clone() else {
                return self
                    .finish_failure(
                        task_id,
                        aicc_error(
                            AiccErrorCode::InternalError,
                            "running task has no pinned Provider binding",
                            false,
                        ),
                    )
                    .await;
            };
            if binding.remote_task_id.is_none() {
                return self
                    .finish_failure(
                        task_id,
                        aicc_error(
                            AiccErrorCode::InternalError,
                            "non-native execution cannot be resumed after restart",
                            false,
                        ),
                    )
                    .await;
            }
            if binding.resume.is_none() {
                return self
                    .finish_failure(
                        task_id,
                        aicc_error(
                            AiccErrorCode::InternalError,
                            "native task has no pinned resume descriptor",
                            false,
                        ),
                    )
                    .await;
            }
            if let Err(error) = binding.resume.as_ref().unwrap().validate() {
                return self.finish_failure(task_id, error).await;
            }

            let mut next_poll_after = initial_poll_after;
            let mut current_state = record.state;
            let active_poll_started = tokio::time::Instant::now();
            let resume = binding
                .resume
                .as_ref()
                .expect("validated native task resume descriptor");
            let active_poll_elapsed_at_start_ms = resume.active_poll_elapsed_ms;
            let remaining_poll_duration = resume.remaining_active_poll_duration();
            let deadline = active_poll_started + remaining_poll_duration;
            let mut retry_delay = Duration::from_millis(100);
            'poll: loop {
                if tokio::time::Instant::now() >= deadline {
                    let error = aicc_error(
                        AiccErrorCode::Timeout,
                        "native Provider task exceeded its polling deadline",
                        false,
                    );
                    lease.terminal_error = Some(error.clone());
                    self.settle(binding.charge.as_ref(), AttemptSettlement::Unknown)
                        .await;
                    return self.finish_failure(task_id, error).await;
                }
                if let Some(delay) = next_poll_after.take().filter(|delay| !delay.is_zero()) {
                    tokio::select! {
                        _ = cancellation.cancelled() => {
                            let elapsed = active_poll_started.elapsed();
                            binding
                                .resume
                                .as_mut()
                                .expect("validated native task resume descriptor")
                                .record_active_poll_session(active_poll_elapsed_at_start_ms, elapsed);
                            let _ = self.store.set_running(task_id, current_state, binding.clone()).await?;
                            return self.current_receipt(task_id).await;
                        }
                        _ = tokio::time::sleep_until((tokio::time::Instant::now() + delay).min(deadline)) => {}
                    }
                }
                if cancellation.is_cancelled() {
                    let elapsed = active_poll_started.elapsed();
                    binding
                        .resume
                        .as_mut()
                        .expect("validated native task resume descriptor")
                        .record_active_poll_session(active_poll_elapsed_at_start_ms, elapsed);
                    let _ = self
                        .store
                        .set_running(task_id, current_state, binding.clone())
                        .await?;
                    return self.current_receipt(task_id).await;
                }
                if tokio::time::Instant::now() >= deadline {
                    continue;
                }
                let polled = tokio::time::timeout_at(
                    deadline,
                    self.providers.poll_native(&binding, cancellation.clone()),
                )
                .await;
                let Ok(polled) = polled else {
                    continue;
                };
                if polled.is_ok() {
                    retry_delay = Duration::from_millis(100);
                }
                match polled {
                    Ok(NativeTaskPoll::Rebound(handle, resume)) => {
                        if let Err(error) = resume.validate() {
                            return self.finish_failure(task_id, error).await;
                        }
                        binding.remote_task_id = Some(handle.remote_task_id.clone());
                        binding.result_artifacts = handle.result_artifacts.clone();
                        binding.cancel_supported = handle.cancel_supported;
                        binding.resume = Some(resume);
                        let state = ExecutionState::from(handle.state);
                        let persist = async {
                            let mut delay = Duration::from_millis(100);
                            loop {
                                match self
                                    .store
                                    .set_running(task_id, state, binding.clone())
                                    .await
                                {
                                    Err(error) if error.retriable => {
                                        tokio::time::sleep(delay).await;
                                        delay = (delay * 2).min(Duration::from_secs(3));
                                    }
                                    result => break result,
                                }
                            }
                        };
                        let persisted = tokio::select! {
                            biased;
                            _ = cancellation.cancelled() => {
                                if binding.cancel_supported {
                                    let _ = self.providers.cancel_native(&binding).await;
                                }
                                self.providers.release_native_inputs(&binding, true).await;
                                return self.current_receipt(task_id).await;
                            }
                            result = tokio::time::timeout_at(deadline, persist) => {
                                match result {
                                    Ok(persisted) => persisted?,
                                    Err(_) => {
                                        self.providers.release_native_inputs(&binding, true).await;
                                        continue 'poll;
                                    }
                                }
                            }
                        };
                        if !persisted {
                            return self.current_receipt(task_id).await;
                        }
                        current_state = state;
                        if let Err(error) = self
                            .tasks
                            .report_state(
                                task_id,
                                state,
                                json_state(
                                    "provider_task_rebound_after_url_fallback",
                                    None,
                                    record.trace_id.as_deref(),
                                ),
                            )
                            .await
                        {
                            if !error.retriable {
                                return self.finish_failure(task_id, error).await;
                            }
                            log::warn!(
                                "native task progress delivery deferred: task_id={} error={}",
                                task_id,
                                error
                            );
                        }
                        next_poll_after = Some(handle.poll_after.unwrap_or(Duration::from_secs(3)));
                    }
                    Ok(NativeTaskPoll::Pending(state, progress, retry_after)) => {
                        if state.is_terminal() {
                            self.settle(binding.charge.as_ref(), AttemptSettlement::Unknown)
                                .await;
                            let error = aicc_error(
                                AiccErrorCode::ProviderError,
                                "terminal Provider task state did not include a final result",
                                false,
                            );
                            return self.finish_failure(task_id, error).await;
                        }
                        current_state = ExecutionState::from(state);
                        let resume = binding
                            .resume
                            .as_mut()
                            .expect("validated native task resume descriptor");
                        resume.record_active_poll_session(
                            active_poll_elapsed_at_start_ms,
                            active_poll_started.elapsed(),
                        );
                        if !self
                            .store
                            .set_running(task_id, current_state, binding.clone())
                            .await?
                        {
                            return self.current_receipt(task_id).await;
                        }
                        if let Err(error) = self
                            .tasks
                            .report_state(
                                task_id,
                                ExecutionState::from(state),
                                json_state(
                                    "provider_progress",
                                    progress.filter(|_| !record.omit_task_input),
                                    record.trace_id.as_deref(),
                                ),
                            )
                            .await
                        {
                            if !error.retriable {
                                return self.finish_failure(task_id, error).await;
                            }
                            log::warn!(
                                "native task progress delivery deferred: task_id={} error={}",
                                task_id,
                                error
                            );
                        }
                        next_poll_after = Some(retry_after.unwrap_or(Duration::from_secs(3)));
                    }
                    Ok(NativeTaskPoll::Complete(output)) => {
                        return self
                            .finish_success(task_id, &record.scope, binding, output, true)
                            .await;
                    }
                    Ok(NativeTaskPoll::Failed(error)) => {
                        self.settle(binding.charge.as_ref(), AttemptSettlement::Unknown)
                            .await;
                        let stopped = error.kind == ProtocolErrorKind::Cancelled;
                        let mut error = provider_failure(error, &binding.provider_instance_name);
                        if stopped {
                            error.details.get_or_insert_with(|| serde_json::json!({}))["upstream_cancel"] =
                                Value::String("stopped".into());
                        }
                        return self.finish_failure(task_id, error).await;
                    }
                    Err(error) => {
                        let materialization_error =
                            matches!(error, NativeTaskResumeError::ResultMaterialization(_));
                        let error = error.into_aicc_error();
                        if materialization_error && error.retriable {
                            log::warn!(
                                "native task result materialization deferred: task_id={} error={}",
                                task_id,
                                error
                            );
                            next_poll_after = Some(retry_delay);
                            retry_delay = (retry_delay * 2).min(Duration::from_secs(3));
                            continue;
                        }
                        self.settle(binding.charge.as_ref(), AttemptSettlement::Unknown)
                            .await;
                        return self.finish_failure(task_id, error).await;
                    }
                }
            }
        }
        .await;
        if result.as_ref().err().is_none_or(|error| !error.retriable) {
            self.remove_active(task_id);
        }
        result
    }

    pub(crate) async fn recover(&self) -> Result<Vec<ExecutionReceipt>, AiccError> {
        let records = self.store.recoverable().await?;
        let task_ids: Vec<String> = records
            .iter()
            .map(|record| record.task_id.clone())
            .collect();
        let results = join_all(records.iter().map(|record| async move {
            if let Some(output) = &record.output {
                return self
                    .commit_staged_success(&record.task_id, output.clone())
                    .await;
            }
            self.drive_native(&record.task_id).await
        }))
        .await;
        let mut receipts = Vec::with_capacity(results.len());
        for (task_id, result) in task_ids.into_iter().zip(results) {
            match result {
                Ok(receipt) => receipts.push(receipt),
                Err(error) => {
                    log::warn!("AICC task recovery: resume failed for task {task_id}: {error}");
                }
            }
        }
        Ok(receipts)
    }

    /// The record of a task, if it is `tenant_id`'s.
    pub(crate) async fn task_record(
        &self,
        tenant_id: &str,
        task_id: &str,
    ) -> Result<Option<ExecutionRecord>, AiccError> {
        Ok(self
            .store
            .get_task(task_id)
            .await?
            .filter(|record| record.scope.tenant_id == tenant_id))
    }

    pub(crate) async fn lookup(
        &self,
        tenant_id: &str,
        caller: &AiccAttribution,
        method: &str,
        idempotency_key: &str,
    ) -> Result<InferenceLookupResponse, AiccError> {
        let scope = IdempotencyScope::new(tenant_id, method, idempotency_key)?;
        let record = self.store.find(&scope).await?;
        let Some(record) = record.filter(|r| r.owned_by(tenant_id, caller)) else {
            return Ok(InferenceLookupResponse {
                state: InferenceState::NotFound,
                task_id: None,
                upstream_cancel: UpstreamCancelStatus::Unknown,
                usage_status: InferenceUsageStatus::Unknown,
                usage: None,
            });
        };
        let state = match record.state {
            ExecutionState::Submitted => InferenceState::Submitted,
            ExecutionState::Queued => InferenceState::Queued,
            ExecutionState::Running => InferenceState::Running,
            ExecutionState::Succeeded => InferenceState::Succeeded,
            ExecutionState::Failed => InferenceState::Failed,
            ExecutionState::Cancelled => InferenceState::Cancelled,
        };
        let upstream_cancel = match record.state {
            ExecutionState::Succeeded => UpstreamCancelStatus::Ended,
            ExecutionState::Cancelled if record.error.as_ref()
                .and_then(|error| error.details.as_ref())
                .and_then(|details| details.get("upstream_cancel"))
                .and_then(Value::as_str) == Some("stopped") => UpstreamCancelStatus::Stopped,
            ExecutionState::Cancelled | ExecutionState::Failed => UpstreamCancelStatus::Unknown,
            _ if record.output.is_some() => UpstreamCancelStatus::Ended,
            _ => match &record.binding {
                Some(binding) if binding.remote_task_id.is_some() && binding.cancel_supported =>
                    UpstreamCancelStatus::Available,
                Some(_) => UpstreamCancelStatus::Unsupported,
                None => match self
                    .active
                    .lock()
                    .expect("active execution lock")
                    .get(&record.task_id)
                    .map(|active| active.mode)
                {
                    Some(
                        crate::protocol::ExecutionMode::Immediate
                        | crate::protocol::ExecutionMode::Stream,
                    ) => UpstreamCancelStatus::Unsupported,
                    _ => UpstreamCancelStatus::Unknown,
                },
            },
        };
        let usage = self
            .usage
            .reported_usage(&record.usage_event_id, &record.task_id)
            .await?
            .filter(|usage| *usage != AiUsage::default());
        Ok(InferenceLookupResponse {
            state,
            task_id: Some(record.task_id),
            upstream_cancel,
            usage_status: if usage.is_some() {
                InferenceUsageStatus::Reported
            } else {
                InferenceUsageStatus::Unknown
            },
            usage,
        })
    }

    pub(crate) async fn cancel(
        &self,
        tenant_id: &str,
        caller: &AiccAttribution,
        task_id: &str,
    ) -> Result<bool, AiccError> {
        let Some(record) = self.store.get_task(task_id).await? else {
            return Ok(false);
        };
        if !record.owned_by(tenant_id, caller) {
            return Err(aicc_error(
                AiccErrorCode::PolicyDenied,
                "only the calling application can cancel this task",
                false,
            ));
        }
        if record.state.is_terminal() || record.output.is_some() {
            return Ok(false);
        }
        if record
            .binding
            .as_ref()
            .is_some_and(|binding| binding.remote_task_id.is_some() && !binding.cancel_supported)
        {
            return Err(aicc_error(
                AiccErrorCode::UnsupportedOperation,
                "the provider task does not support cancellation",
                false,
            ));
        }
        let controller = task_actor(
            &record.user_id,
            record.attribution.as_ref(),
            record.caller_app_id.as_deref(),
        )?;
        let active = self
            .active
            .lock()
            .expect("active execution lock")
            .get(task_id)
            .map(|active| active.cancel.clone());
        if let Some(cancel) = active {
            if !self.store.try_cancel(task_id).await? {
                return Ok(false);
            }
            cancel.cancel();
            self.remove_active(task_id);
            if let Some(binding) = record
                .binding
                .as_ref()
                .filter(|b| b.remote_task_id.is_some())
            {
                self.settle(binding.charge.as_ref(), AttemptSettlement::Unknown)
                    .await;
            }
            self.log_llm_terminal(task_id, false).await;
            if let Some(binding) = record
                .binding
                .as_ref()
                .filter(|binding| binding.cancel_supported && binding.remote_task_id.is_some())
            {
                let _ = self.providers.cancel_native(binding).await;
            }
            if let Some(binding) = record.binding.as_ref() {
                self.providers.release_native_inputs(binding, true).await;
            }
            self.tasks.cancel_task(task_id, controller).await?;
            return Ok(true);
        }
        let Some(binding) = record
            .binding
            .as_ref()
            .filter(|binding| binding.cancel_supported && binding.remote_task_id.is_some())
        else {
            return Ok(false);
        };
        let accepted = match self.providers.cancel_native(binding).await {
            Ok(accepted) => accepted,
            Err(
                NativeTaskResumeError::Protocol(_)
                | NativeTaskResumeError::ResultMaterialization(_),
            ) => return Ok(false),
            Err(error) => {
                let error = error.into_aicc_error();
                self.finish_failure(task_id, error.clone()).await?;
                return Err(error);
            }
        };
        if !accepted || !self.store.try_cancel(task_id).await? {
            return Ok(false);
        }
        self.settle(binding.charge.as_ref(), AttemptSettlement::Unknown)
            .await;
        self.log_llm_terminal(task_id, false).await;
        self.tasks.cancel_task(task_id, controller).await?;
        Ok(true)
    }

    async fn consume_stream(
        &self,
        record: &ExecutionRecord,
        binding: PinnedProviderTask,
        mut stream: ProtocolStream,
        cancellation: Cancellation,
    ) -> Result<ExecutionReceipt, AiccError> {
        let task_id = record.task_id.as_str();
        let trace_id = record.trace_id.as_deref();
        loop {
            let event = tokio::select! {
                _ = cancellation.cancelled() => {
                    self.settle(binding.charge.as_ref(), AttemptSettlement::Unknown)
                        .await;
                    self.remove_active(task_id);
                    return self.current_receipt(task_id).await;
                }
                event = stream.events.next() => event,
            };
            let Some(event) = event else {
                break;
            };
            match event {
                Ok(ProtocolEvent::Delta(delta)) => {
                    let delta = if record.omit_task_input {
                        let Some(text) = task_text_delta(&delta) else {
                            continue;
                        };
                        text
                    } else {
                        delta
                    };
                    self.tasks
                        .report_state(
                            task_id,
                            ExecutionState::Running,
                            json_state("delta", Some(delta), trace_id),
                        )
                        .await?;
                }
                Ok(ProtocolEvent::Progress(progress)) => {
                    self.tasks
                        .report_state(
                            task_id,
                            ExecutionState::Running,
                            json_state(
                                "progress",
                                (!record.omit_task_input).then_some(progress),
                                trace_id,
                            ),
                        )
                        .await?;
                }
                Ok(ProtocolEvent::Final(output)) => {
                    return self
                        .finish_success(task_id, &record.scope, binding, output, true)
                        .await;
                }
                Err(error) => {
                    self.settle(binding.charge.as_ref(), AttemptSettlement::Unknown)
                        .await;
                    let error = provider_failure(error, &binding.provider_instance_name);
                    return self.finish_failure(task_id, error).await;
                }
            }
        }
        self.settle(binding.charge.as_ref(), AttemptSettlement::Unknown)
            .await;
        self.finish_failure(
            task_id,
            aicc_error(
                AiccErrorCode::ProviderError,
                "Provider stream ended without a final result",
                false,
            ),
        )
        .await
    }

    async fn finish_success(
        &self,
        task_id: &str,
        scope: &IdempotencyScope,
        binding: PinnedProviderTask,
        mut output: ProtocolOutput,
        publish_output: bool,
    ) -> Result<ExecutionReceipt, AiccError> {
        self.providers.release_native_inputs(&binding, false).await;
        binding.fill_measured_usage(&mut output);
        output.usage = output.usage.filter(|usage| *usage != AiUsage::default());
        let finance_snapshot = self
            .providers
            .completion_cost(&binding, &output)
            .map(validate_completion_cost)
            .transpose();
        let charged = self
            .settle(
                binding.charge.as_ref(),
                match &output.usage {
                    Some(usage) => AttemptSettlement::Usage(
                        usage.clone(),
                        binding.api_type,
                        finance_snapshot.as_ref().ok().cloned().flatten(),
                    ),
                    None => AttemptSettlement::Unknown,
                },
            )
            .await;
        let credit = (
            charged,
            binding
                .charge
                .as_ref()
                .map(|charge| charge.subjects.clone())
                .unwrap_or_default(),
        );
        if !publish_output {
            self.remove_active(task_id);
            if let Some(mut usage) = output.usage {
                usage.cost = finance_snapshot.ok().flatten();
                self.record_usage_completion(
                    task_id,
                    scope,
                    &binding,
                    &usage,
                    usage.cost.clone(),
                    credit,
                )
                .await?;
            }
            return self.current_receipt(task_id).await;
        }
        if let Err(error) = output.validate_canonical_type(binding.api_type) {
            return self.finish_failure(task_id, error.into()).await;
        }
        let finance_snapshot = match finance_snapshot {
            Ok(cost) => cost,
            Err(error) => return self.finish_failure(task_id, error).await,
        };
        let mut output = match ExecutionOutput::try_from(output) {
            Ok(output) => output,
            Err(error) => return self.finish_failure(task_id, error).await,
        };
        output.usage.cost = finance_snapshot.clone();
        output.cost = finance_snapshot.clone();
        if let Err(error) = check_result_payload(&output, binding.api_type == ApiType::Llm) {
            return self.finish_failure(task_id, error).await;
        }
        if let Err(error) = self
            .record_usage_completion(
                task_id,
                scope,
                &binding,
                &output.usage,
                finance_snapshot,
                credit,
            )
            .await
        {
            return self.finish_failure(task_id, error).await;
        }
        if !self.store.stage_output(task_id, output.clone()).await? {
            self.remove_active(task_id);
            return self.current_receipt(task_id).await;
        }
        self.commit_staged_success(task_id, output).await
    }

    /// Bills what a failed attempt already consumed.
    ///
    /// A Provider that reports usage before failing has already charged for
    /// those tokens, seconds, or images. The attempt is therefore settled with
    /// its own usage and written to the usage ledger, so the cost is not lost;
    /// the partial output is still discarded and the task still ends failed.
    async fn finish_failure_with_usage(
        &self,
        task_id: &str,
        scope: &IdempotencyScope,
        binding: &PinnedProviderTask,
        error: AiccError,
        usage: AiUsage,
        credit: (Option<SettledCharge>, Vec<String>),
    ) -> Result<ExecutionReceipt, AiccError> {
        let finance_snapshot = binding.completion_cost(&usage);
        if let Err(error) = self
            .record_usage_completion(task_id, scope, binding, &usage, finance_snapshot, credit)
            .await
        {
            return self.finish_failure(task_id, error).await;
        }
        self.finish_failure(task_id, error).await
    }

    /// Writes the usage ledger entry of one attempt.
    async fn record_usage_completion(
        &self,
        task_id: &str,
        scope: &IdempotencyScope,
        binding: &PinnedProviderTask,
        usage: &AiUsage,
        finance_snapshot: Option<AiCost>,
        (credit, subjects): (Option<SettledCharge>, Vec<String>),
    ) -> Result<(), AiccError> {
        let record = self.store.get_task(task_id).await?.ok_or_else(|| {
            aicc_error(
                AiccErrorCode::InternalError,
                "execution state disappeared before usage completion",
                false,
            )
        })?;
        let operator_id = record
            .attribution
            .as_ref()
            .and_then(|attribution| attribution.operator_id.clone())
            .filter(|operator| operator != &record.user_id);
        let completed_at_ms = current_time_ms()?;
        self.usage
            .write_once(UsageCompletion {
                event_id: record.usage_event_id,
                tenant_id: scope.tenant_id.clone(),
                user_id: record.user_id,
                caller_app_id: record.caller_app_id,
                task_id: task_id.to_string(),
                trace_id: record.trace_id,
                idempotency_key: scope.key.clone(),
                method: scope.method.clone(),
                capability: capability_name(binding.api_type).to_string(),
                request_model: record.request_model,
                provider_instance_name: binding.provider_instance_name.clone(),
                provider_model: binding.exact_model.clone(),
                usage: usage.clone(),
                pricing_origin: finance_snapshot
                    .as_ref()
                    .and_then(|_| binding.cost_origin(usage)),
                finance_snapshot,
                operator_id,
                attribution: record.attribution,
                credit,
                subjects,
                completed_at_ms,
                fallback_from: binding.fallback_from.clone(),
            })
            .await
    }

    async fn commit_staged_success(
        &self,
        task_id: &str,
        output: ExecutionOutput,
    ) -> Result<ExecutionReceipt, AiccError> {
        if let Err(error) = check_result_payload(&output, false) {
            return self.finish_failure(task_id, error).await;
        }
        if let Err(error) = self.tasks.commit_result(task_id, &output).await {
            if !error.retriable {
                self.remove_active(task_id);
            }
            return Err(error);
        }
        if self.store.try_complete(task_id, output.clone()).await? {
            self.log_llm_terminal(task_id, true).await;
        }
        self.remove_active(task_id);
        self.current_receipt(task_id).await
    }

    async fn finish_failure(
        &self,
        task_id: &str,
        error: AiccError,
    ) -> Result<ExecutionReceipt, AiccError> {
        let record = self.store.get_task(task_id).await?;
        if let Some(binding) = record.as_ref().and_then(|record| record.binding.as_ref()) {
            self.providers.release_native_inputs(binding, true).await;
        }
        if self.store.try_fail(task_id, error.clone()).await? {
            self.log_llm_terminal(task_id, false).await;
            let task_error = if record.is_some_and(|record| record.omit_task_input) {
                aicc_error(error.code, error.code.as_str(), error.retriable)
            } else {
                error
            };
            self.tasks.fail_task(task_id, &task_error).await?;
        }
        self.remove_active(task_id);
        self.current_receipt(task_id).await
    }

    async fn log_llm_terminal(&self, task_id: &str, succeeded: bool) {
        let level = if succeeded {
            log::Level::Info
        } else {
            log::Level::Warn
        };
        if !log::log_enabled!(level) {
            return;
        }
        let Ok(Some(record)) = self.store.get_task(task_id).await else {
            return;
        };
        if record.scope.method != buckyos_api::ai_methods::CHAT_COMPLETIONS_CREATE {
            return;
        }
        let mut event = llm_log_metadata(&record);
        if succeeded {
            let Some(output) = record.output.as_ref() else {
                return;
            };
            let Some(mut response) = output.value.as_object().cloned() else {
                return;
            };
            response.insert("task_id".into(), serde_json::json!(record.task_id));
            response.insert("status".into(), serde_json::json!(record.state));
            response.insert("usage".into(), serde_json::json!(output.usage));
            if let Some(cost) = &output.cost {
                response.insert("cost".into(), serde_json::json!(cost));
            }
            event["response"] = Value::Object(response);
            log::info!("aicc.llm.output {}", event);
        } else if let Some(error) = record.error.as_ref() {
            event["error"] = serde_json::json!({
                "code": error.code,
                "retriable": error.retriable,
            });
            log::warn!("aicc.llm.error {}", event);
        }
    }

    async fn current_receipt(&self, task_id: &str) -> Result<ExecutionReceipt, AiccError> {
        self.store
            .get_task(task_id)
            .await?
            .map(ExecutionReceipt::from)
            .ok_or_else(|| {
                aicc_error(
                    AiccErrorCode::InternalError,
                    "execution state disappeared",
                    false,
                )
            })
    }

    fn remove_active(&self, task_id: &str) {
        self.active
            .lock()
            .expect("active execution lock")
            .remove(task_id);
    }
}

fn task_text_delta(delta: &Value) -> Option<Value> {
    let content = delta.get("content").unwrap_or(delta);
    let kind = content.get("type")?.as_str()?;
    if !matches!(kind, "text" | "text_delta" | "thinking" | "thinking_delta") {
        return None;
    }
    let text = content.get("text")?.as_str()?;
    let mut result = serde_json::json!({"type": kind, "text": text});
    if delta.get("content").is_some() {
        result = serde_json::json!({"content": result});
    }
    for key in ["index", "output_index", "content_index"] {
        if let Some(index) = delta.get(key).and_then(Value::as_u64) {
            result[key] = Value::from(index);
        }
    }
    Some(result)
}

/// Task progress projection in the typed `aicc.compute` shape
/// (`AiccComputeTaskData`): `request` carries the trace id, `progress.status`
/// the state kind and `progress.events` the reported event.
fn json_state(kind: &str, value: Option<Value>, trace_id: Option<&str>) -> Value {
    let mut event = Map::new();
    event.insert("kind".into(), Value::String(kind.into()));
    if let Some(value) = value {
        event.insert("value".into(), value);
    }
    let data = AiccComputeTaskData {
        request: AiccComputeTaskRequest {
            version: 1,
            trace_id: trace_id.map(str::to_string),
            ..Default::default()
        },
        progress: Some(AiccComputeProgress {
            status: Some(kind.to_string()),
            updated_at_ms: current_time_ms().ok(),
            events: vec![Value::Object(event)],
        }),
        result: None,
        error: None,
    };
    serde_json::to_value(data).unwrap_or(Value::Null)
}

fn aicc_error(code: AiccErrorCode, message: &str, retriable: bool) -> AiccError {
    let mut error = AiccError::new(code, message);
    error.retriable = retriable;
    error
}

fn usage_event_id(task_id: &str) -> String {
    format!("aicc-usage-{}", hex_digest(task_id.as_bytes()))
}

fn current_time_ms() -> Result<i64, AiccError> {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| {
            aicc_error(
                AiccErrorCode::InternalError,
                "system clock is before the Unix epoch",
                false,
            )
        })?
        .as_millis();
    i64::try_from(millis).map_err(|_| {
        aicc_error(
            AiccErrorCode::InternalError,
            "completion timestamp exceeds the supported range",
            false,
        )
    })
}

fn validate_completion_cost(mut cost: AiCost) -> Result<AiCost, AiccError> {
    cost.currency = cost.currency.trim().to_ascii_uppercase();
    if !cost.amount.is_finite() || cost.amount < 0.0 || cost.currency.is_empty() {
        return Err(aicc_error(
            AiccErrorCode::ProviderError,
            "Provider completion returned an invalid final cost",
            false,
        ));
    }
    Ok(cost)
}

fn capability_name(api_type: ApiType) -> &'static str {
    match api_type.capability() {
        Capability::Llm => "llm",
        Capability::Embedding => "embedding",
        Capability::Rerank => "rerank",
        Capability::Decision => "decision",
        Capability::Image => "image",
        Capability::Vision => "vision",
        Capability::Audio => "audio",
        Capability::Video => "video",
        Capability::Agent => "agent",
    }
}

impl From<ProtocolErrorKind> for ExecutionState {
    fn from(value: ProtocolErrorKind) -> Self {
        if value == ProtocolErrorKind::Cancelled {
            Self::Cancelled
        } else {
            Self::Failed
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::call::{LoweringRevisions, PricingSource, ResolvedPricing};
    use crate::catalog::Pricing;
    use crate::catalog::PricingWeekday;
    use crate::protocol::{
        CodecContext, CodecInput, CodecLimits, CredentialAudit, CredentialKind, ExecutionMode,
        NativeTaskHandle, ResolvedCredential,
    };
    use buckyos_api::{AiccCall, LlmChatInvokeRequest};
    use futures_util::stream;
    use serde_json::json;
    use std::collections::{BTreeSet, VecDeque};
    use std::sync::Once;
    use std::time::Duration;

    struct LlmTestLogger(Mutex<Vec<(String, Value)>>);

    static LLM_TEST_LOGGER: LlmTestLogger = LlmTestLogger(Mutex::new(Vec::new()));
    static INIT_LLM_TEST_LOGGER: Once = Once::new();

    impl log::Log for LlmTestLogger {
        fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
            metadata.level() <= log::Level::Info
        }

        fn log(&self, record: &log::Record<'_>) {
            let message = record.args().to_string();
            let Some((kind, body)) = message.split_once(' ') else {
                return;
            };
            if !kind.starts_with("aicc.") {
                return;
            }
            let Ok(event) = serde_json::from_str::<Value>(body) else {
                return;
            };
            if event["trace_id"]
                .as_str()
                .is_some_and(|trace| trace.starts_with("llm-log-test-"))
            {
                self.0.lock().unwrap().push((kind.to_owned(), event));
            }
        }

        fn flush(&self) {}
    }

    fn init_llm_test_logger() {
        INIT_LLM_TEST_LOGGER.call_once(|| {
            log::set_logger(&LLM_TEST_LOGGER).unwrap();
            log::set_max_level(log::LevelFilter::Info);
        });
    }

    fn log_events(prefix: &str, trace_id: &str) -> Vec<(String, Value)> {
        LLM_TEST_LOGGER
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|(kind, event)| kind.starts_with(prefix) && event["trace_id"] == trace_id)
            .cloned()
            .collect()
    }

    fn llm_log_events(trace_id: &str) -> Vec<(String, Value)> {
        log_events("aicc.llm.", trace_id)
    }

    #[derive(Default)]
    struct MemoryStore {
        scopes: Mutex<BTreeMap<IdempotencyScope, ExecutionRecord>>,
        tasks: Mutex<BTreeMap<String, IdempotencyScope>>,
        set_running_error: Mutex<Option<AiccError>>,
        persistent_running_error: Mutex<Option<AiccError>>,
        fail_error: Mutex<Option<AiccError>>,
    }

    #[async_trait]
    impl ExecutionStore for MemoryStore {
        async fn claim(&self, initial: ExecutionRecord) -> Result<IdempotencyClaim, AiccError> {
            let mut scopes = self.scopes.lock().unwrap();
            if let Some(existing) = scopes.get(&initial.scope) {
                return Ok(if existing.body_fingerprint == initial.body_fingerprint {
                    IdempotencyClaim::Existing(existing.clone())
                } else {
                    IdempotencyClaim::Conflict
                });
            }
            self.tasks
                .lock()
                .unwrap()
                .insert(initial.task_id.clone(), initial.scope.clone());
            scopes.insert(initial.scope.clone(), initial.clone());
            Ok(IdempotencyClaim::Created(initial))
        }

        async fn get_task(&self, task_id: &str) -> Result<Option<ExecutionRecord>, AiccError> {
            let tasks = self.tasks.lock().unwrap();
            let Some(scope) = tasks.get(task_id) else {
                return Ok(None);
            };
            Ok(self.scopes.lock().unwrap().get(scope).cloned())
        }

        async fn set_running(
            &self,
            task_id: &str,
            state: ExecutionState,
            binding: PinnedProviderTask,
        ) -> Result<bool, AiccError> {
            if let Some(error) = self.persistent_running_error.lock().unwrap().clone() {
                return Err(error);
            }
            if let Some(error) = self.set_running_error.lock().unwrap().take() {
                return Err(error);
            }
            self.mutate(task_id, |record| {
                if record.state.is_terminal() {
                    return false;
                }
                record.state = state;
                record.binding = Some(binding);
                true
            })
        }

        async fn stage_output(
            &self,
            task_id: &str,
            output: ExecutionOutput,
        ) -> Result<bool, AiccError> {
            self.mutate(task_id, |record| {
                if record.state.is_terminal() {
                    return false;
                }
                record.output = Some(output);
                true
            })
        }

        async fn try_complete(
            &self,
            task_id: &str,
            output: ExecutionOutput,
        ) -> Result<bool, AiccError> {
            self.mutate(task_id, |record| {
                if record.state.is_terminal() {
                    return false;
                }
                record.state = ExecutionState::Succeeded;
                record.output = Some(output);
                true
            })
        }

        async fn try_fail(&self, task_id: &str, error: AiccError) -> Result<bool, AiccError> {
            if let Some(error) = self.fail_error.lock().unwrap().take() {
                return Err(error);
            }
            self.mutate(task_id, |record| {
                if record.state.is_terminal() {
                    return false;
                }
                record.state = if error.code == AiccErrorCode::Cancelled {
                    ExecutionState::Cancelled
                } else {
                    ExecutionState::Failed
                };
                record.error = Some(error);
                true
            })
        }

        async fn try_cancel(&self, task_id: &str) -> Result<bool, AiccError> {
            self.mutate(task_id, |record| {
                if record.state.is_terminal() || record.output.is_some() {
                    return false;
                }
                record.state = ExecutionState::Cancelled;
                record.error = Some(aicc_error(
                    AiccErrorCode::Cancelled,
                    "task was cancelled",
                    false,
                ));
                true
            })
        }

        async fn recoverable(&self) -> Result<Vec<ExecutionRecord>, AiccError> {
            Ok(self
                .scopes
                .lock()
                .unwrap()
                .values()
                .filter(|record| !record.state.is_terminal())
                .cloned()
                .collect())
        }

        async fn find(
            &self,
            scope: &IdempotencyScope,
        ) -> Result<Option<ExecutionRecord>, AiccError> {
            Ok(self.scopes.lock().unwrap().get(scope).cloned())
        }
    }

    impl MemoryStore {
        fn mutate(
            &self,
            task_id: &str,
            mutation: impl FnOnce(&mut ExecutionRecord) -> bool,
        ) -> Result<bool, AiccError> {
            let tasks = self.tasks.lock().unwrap();
            let scope = tasks.get(task_id).ok_or_else(|| {
                aicc_error(AiccErrorCode::InternalError, "test task missing", false)
            })?;
            let mut scopes = self.scopes.lock().unwrap();
            Ok(mutation(scopes.get_mut(scope).unwrap()))
        }
    }

    #[derive(Default)]
    struct MemoryTasks {
        next_id: Mutex<u64>,
        by_key: Mutex<BTreeMap<String, TaskBinding>>,
        specs: Mutex<Vec<TaskSpec>>,
        trace_by_task: Mutex<BTreeMap<String, Option<String>>>,
        events: Mutex<Vec<(String, ExecutionState, Value)>>,
        completed: Mutex<Vec<(String, Option<String>)>>,
        commit_error: Mutex<Option<AiccError>>,
        report_error: Mutex<Option<AiccError>>,
        failed: Mutex<Vec<(String, Option<String>)>>,
        failure_data: Mutex<Vec<AiccError>>,
        cancelled: Mutex<Vec<(String, Option<String>, ActorRef)>>,
    }

    impl MemoryTasks {
        fn trace_for_task(&self, task_id: &str) -> Option<String> {
            self.trace_by_task
                .lock()
                .unwrap()
                .get(task_id)
                .cloned()
                .flatten()
        }
    }

    #[async_trait]
    impl TaskManagerPort for MemoryTasks {
        async fn ensure_task(&self, spec: TaskSpec) -> Result<TaskBinding, AiccError> {
            let key = format!(
                "{}:{}:{}",
                spec.tenant_id, spec.method, spec.idempotency_key
            );
            let mut by_key = self.by_key.lock().unwrap();
            if let Some(binding) = by_key.get(&key) {
                return Ok(binding.clone());
            }
            self.specs.lock().unwrap().push(spec.clone());
            let mut next = self.next_id.lock().unwrap();
            *next += 1;
            let binding = TaskBinding {
                task_id: format!("task-{next}"),
                event_ref: format!("task-{next}/events"),
            };
            self.trace_by_task
                .lock()
                .unwrap()
                .insert(binding.task_id.clone(), spec.trace_id);
            by_key.insert(key, binding.clone());
            Ok(binding)
        }

        async fn report_state(
            &self,
            task_id: &str,
            state: ExecutionState,
            data: Value,
        ) -> Result<(), AiccError> {
            if let Some(error) = self.report_error.lock().unwrap().take() {
                return Err(error);
            }
            self.events
                .lock()
                .unwrap()
                .push((task_id.into(), state, data));
            Ok(())
        }

        async fn commit_result(
            &self,
            task_id: &str,
            _output: &ExecutionOutput,
        ) -> Result<(), AiccError> {
            if let Some(error) = self.commit_error.lock().unwrap().clone() {
                return Err(error);
            }
            self.completed
                .lock()
                .unwrap()
                .push((task_id.into(), self.trace_for_task(task_id)));
            Ok(())
        }

        async fn fail_task(&self, task_id: &str, error: &AiccError) -> Result<(), AiccError> {
            self.failure_data.lock().unwrap().push(error.clone());
            self.failed
                .lock()
                .unwrap()
                .push((task_id.into(), self.trace_for_task(task_id)));
            Ok(())
        }

        async fn cancel_task(&self, task_id: &str, controller: ActorRef) -> Result<(), AiccError> {
            self.cancelled.lock().unwrap().push((
                task_id.into(),
                self.trace_for_task(task_id),
                controller,
            ));
            Ok(())
        }
    }

    #[derive(Default)]
    struct MemoryUsage {
        writes: Mutex<BTreeMap<String, UsageCompletion>>,
    }

    #[async_trait]
    impl UsageCompletionPort for MemoryUsage {
        async fn reported_usage(
            &self,
            event_id: &str,
            task_id: &str,
        ) -> Result<Option<AiUsage>, AiccError> {
            Ok(self
                .writes
                .lock()
                .unwrap()
                .get(event_id)
                .filter(|entry| entry.task_id == task_id)
                .map(|entry| entry.usage.clone()))
        }

        async fn write_once(&self, completion: UsageCompletion) -> Result<(), AiccError> {
            self.writes
                .lock()
                .unwrap()
                .entry(completion.event_id.clone())
                .or_insert(completion);
            Ok(())
        }
    }

    enum StartPlan {
        Pending,
        SlowImmediate(tokio::sync::oneshot::Receiver<ProtocolOutput>),
        Success(ProviderExecution),
        Failure(ProviderStartFailure),
    }

    #[derive(Default)]
    struct FakeProviders {
        starts: Mutex<Vec<String>>,
        start_generations: Mutex<Vec<u64>>,
        plans: Mutex<VecDeque<StartPlan>>,
        polls: Mutex<VecDeque<NativeTaskPoll>>,
        poll_error: Mutex<Option<NativeTaskResumeError>>,
        poll_errors: Mutex<VecDeque<NativeTaskResumeError>>,
        polled_ids: Mutex<Vec<Option<String>>>,
        cancelled_ids: Mutex<Vec<Option<String>>>,
        cancel_result: Mutex<bool>,
        cancel_error: Mutex<Option<NativeTaskResumeError>>,
        completion_cost: Mutex<Option<AiCost>>,
        released_inputs: Mutex<Vec<(Option<String>, bool)>>,
    }

    #[async_trait]
    impl ProviderExecutionPort for FakeProviders {
        async fn release_native_inputs(&self, binding: &PinnedProviderTask, outcome_unknown: bool) {
            self.released_inputs.lock().unwrap().push((binding.remote_task_id.clone(), outcome_unknown));
        }

        async fn start(
            &self,
            runtime_generation: u64,
            call: &ResolvedProviderCall,
            cancellation: Cancellation,
        ) -> Result<ProviderExecution, ProviderStartFailure> {
            self.starts.lock().unwrap().push(call.exact_model.clone());
            self.start_generations
                .lock()
                .unwrap()
                .push(runtime_generation);
            let plan = self.plans.lock().unwrap().pop_front().unwrap();
            match plan {
                StartPlan::Pending => {
                    cancellation.cancelled().await;
                    Err(ProviderStartFailure::after_accept(ProtocolError::new(
                        ProtocolErrorKind::Cancelled,
                        "Provider request was cancelled",
                    )))
                }
                StartPlan::SlowImmediate(response) => {
                    Ok(ProviderExecution::Immediate(response.await.unwrap()))
                }
                StartPlan::Success(result) => Ok(result),
                StartPlan::Failure(error) => Err(error),
            }
        }

        async fn poll_native(
            &self,
            binding: &PinnedProviderTask,
            _cancellation: Cancellation,
        ) -> Result<NativeTaskPoll, NativeTaskResumeError> {
            self.polled_ids
                .lock()
                .unwrap()
                .push(binding.remote_task_id.clone());
            if let Some(error) = self.poll_errors.lock().unwrap().pop_front() {
                return Err(error);
            }
            if let Some(error) = self.poll_error.lock().unwrap().clone() {
                return Err(error);
            }
            Ok(self.polls.lock().unwrap().pop_front().unwrap())
        }

        async fn cancel_native(
            &self,
            binding: &PinnedProviderTask,
        ) -> Result<bool, NativeTaskResumeError> {
            self.cancelled_ids
                .lock()
                .unwrap()
                .push(binding.remote_task_id.clone());
            if let Some(error) = self.cancel_error.lock().unwrap().clone() {
                return Err(error);
            }
            Ok(*self.cancel_result.lock().unwrap())
        }

        fn completion_cost(
            &self,
            binding: &PinnedProviderTask,
            output: &ProtocolOutput,
        ) -> Option<AiCost> {
            self.completion_cost
                .lock()
                .unwrap()
                .clone()
                .or_else(|| output.usage.as_ref()?.cost.clone())
                .or_else(|| {
                    binding
                        .pricing
                        .as_ref()
                        .and_then(|pricing| pricing.completion_cost(output.usage.as_ref()?))
                })
        }
    }

    fn output(text: &str) -> ProtocolOutput {
        ProtocolOutput {
            value: json!({"text": text}),
            usage: Some(AiUsage {
                input_tokens: Some(2),
                output_tokens: Some(1),
                total_tokens: Some(3),
                request_units: None,
                ..AiUsage::default()
            }),
            artifacts: Vec::new(),
        }
    }

    fn resume_descriptor() -> NativeTaskResumeDescriptor {
        let reference = "system-config://secrets/aicc/fixed-provider".to_string();
        NativeTaskResumeDescriptor {
            base_url: "https://fixed-provider.invalid/v1".into(),
            credential: Some(ResumeCredential {
                fingerprint: credential_reference_fingerprint(&reference),
                reference,
                kind: ResumeCredentialKind::Bearer,
                header_name: None,
            }),
            input_leases: Vec::new(),
            resolved_parameters: BTreeMap::from([("provider_model_id".into(), json!("model"))]),
            resource_access_context: ResourceAccessContext::new("tenant-a", "alice", "request-a")
                .unwrap(),
            output_video_seconds: None,
            request_timeout_ms: 10_000,
            max_poll_duration_ms: 30 * 60 * 1_000,
            active_poll_elapsed_ms: 0,
            max_request_bytes: 1_024,
            max_response_bytes: 2_048,
            url_fallback: None,
        }
    }

    #[test]
    fn native_task_poll_budget_survives_restart_without_counting_downtime() {
        let mut resume = resume_descriptor();
        resume.max_poll_duration_ms = 24 * 60 * 60 * 1_000;
        resume.active_poll_elapsed_ms = 60 * 60 * 1_000;

        let encoded = serde_json::to_value(&resume).unwrap();
        resume = serde_json::from_value(encoded).unwrap();
        assert_eq!(
            resume.remaining_active_poll_duration(),
            Duration::from_secs(23 * 60 * 60)
        );

        resume.record_active_poll_session(60 * 60 * 1_000, Duration::from_secs(2 * 60 * 60));
        assert_eq!(resume.active_poll_elapsed_ms, 3 * 60 * 60 * 1_000);
        assert_eq!(
            resume.remaining_active_poll_duration(),
            Duration::from_secs(21 * 60 * 60)
        );
    }

    pub(crate) fn call(instance: &str) -> ResolvedProviderCall {
        let request = LlmChatInvokeRequest::new(format!("model@{instance}"), Vec::new());
        ResolvedProviderCall {
            fallback_from: None,
            reported_cost_currency: None,
            pricing_context: Default::default(),
            exact_model: format!("model@{instance}"),
            provider_model_id: "model".into(),
            provider_instance_name: instance.into(),
            provider_profile_id: "fake".into(),
            protocol_adapter_id: "fake-adapter".into(),
            model_driver_id: "fake".into(),
            origin_model_id: "model".into(),
            variant: None,
            method: "chat.completions.create".into(),
            api_type: ApiType::Llm,
            operation: "fake.create".into(),
            execution_mode: ExecutionMode::Immediate,
            input: CodecInput {
                canonical_request: AiccCall::ChatCompletionsCreate(request),
                resolved_parameters: BTreeMap::new(),
            },
            context: CodecContext {
                state_namespace: None,
                base_url: "https://fake.invalid".into(),
                state_coordinate: buckyos_api::ProviderStateCoordinate {
                    provider_profile_id: "fake".into(),
                    adapter_type: "fake-adapter".into(),
                    origin_provider: "fake".into(),
                    origin_model: "model".into(),
                },
                credential: Some(ResolvedCredential::bearer("credential-1", "secret").unwrap()),
                resources: BTreeMap::new(),
                limits: CodecLimits {
                    request_timeout: Duration::from_secs(10),
                    max_request_bytes: 1024,
                    max_response_bytes: 1024,
                },
            },
            credential: CredentialAudit {
                kind: CredentialKind::Bearer,
                anonymous_ref: crate::protocol::AnonymousCredentialRef::from_reference(
                    "credential-1",
                )
                .unwrap(),
            },
            credential_reference: "credential-1".into(),
            credential_header_name: None,
            resource_requirements: Vec::new(),
            resource_leases: Vec::new(),
            enabled_capabilities: Vec::new(),
            input_limits: BTreeMap::new(),
            resource_access_context: Some(
                ResourceAccessContext::new("tenant-1", "user-1", "request-1").unwrap(),
            ),
            pricing: ResolvedPricing {
                source: PricingSource::RouteEstimate,
                pricing: None,
                matched_amount: None,
                estimated_cost: None,
                basis: None,
            },
            revisions: LoweringRevisions {
                catalog_target_seq: 1,
                model_driver_iat: Some(1),
                provider_rules_iat: Some(1),
                inventory_revision: "inv-1".into(),
            },
        }
    }

    fn time_window(
        from: &str,
        to: &str,
        days: Option<Vec<PricingWeekday>>,
        input_token: Option<f64>,
        output_token: Option<f64>,
    ) -> PricingTimeWindow {
        PricingTimeWindow {
            cache_write_input_token: None,
            cache_write_1h_input_token: None,
            audio_input_token: None,
            image_input_token: None,
            audio_output_token: None,
            image_output_token: None,
            from: from.into(),
            to: to.into(),
            utc_offset_minutes: 480,
            days,
            input_token,
            output_token,
            cache_input_token: None,
            unit: None,
            amount: None,
            video_input_token: None,
            video_output_token: None,
        }
    }

    /// Epoch 0 is a Thursday 00:00 UTC, so with a +08:00 offset `at(3600)` is
    /// Thursday 09:00 local -- inside a 09:00-12:00 peak window.
    fn at(secs: u64) -> std::time::SystemTime {
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs)
    }

    #[test]
    fn time_window_matches_local_peak_hours() {
        let window = time_window("09:00", "12:00", None, Some(9e-6), None);
        assert!(time_window_matches(&window, at(3600)));
        assert!(!time_window_matches(&window, at(0)));
        // `to` is exclusive.
        assert!(!time_window_matches(&window, at(4 * 3600)));
    }

    #[test]
    fn time_window_honours_weekday_filter() {
        let thursday = time_window(
            "09:00",
            "12:00",
            Some(vec![PricingWeekday::Thu]),
            None,
            None,
        );
        let monday = time_window(
            "09:00",
            "12:00",
            Some(vec![PricingWeekday::Mon]),
            None,
            None,
        );
        assert!(time_window_matches(&thursday, at(3600)));
        assert!(!time_window_matches(&monday, at(3600)));
    }

    #[test]
    fn time_window_wraps_past_midnight() {
        let window = time_window("22:00", "02:00", None, None, None);
        // Thursday 23:00 and Friday 01:00 local both fall inside.
        assert!(time_window_matches(&window, at(15 * 3600)));
        assert!(time_window_matches(&window, at(17 * 3600)));
        assert!(!time_window_matches(&window, at(4 * 3600)));
    }

    #[test]
    fn time_window_override_only_replaces_declared_fields() {
        let base = Pricing {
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
            input_token: Some(1e-6),
            output_token: Some(4e-6),
            cache_input_token: Some(1e-7),
            estimated_cost: None,
            unit: None,
            amount: None,
            rules: Vec::new(),
            tiers: None,
            time_windows: Vec::new(),
            addons: Vec::new(),
            video_input_token: None,
            video_output_token: None,
        };
        let window = time_window("09:00", "12:00", None, Some(9e-6), None);
        let merged = apply_time_window(&base, Some(&window));
        assert_eq!(merged.input_token, Some(9e-6));
        // Untouched fields keep the base (off-peak) rates.
        assert_eq!(merged.output_token, Some(4e-6));
        assert_eq!(merged.cache_input_token, Some(1e-7));
        // Already resolved, so a second pass cannot re-apply it.
        assert!(merged.time_windows.is_empty());
    }

    #[test]
    fn apply_time_window_without_match_returns_base() {
        let base = Pricing {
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
            input_token: Some(1e-6),
            output_token: Some(4e-6),
            cache_input_token: None,
            estimated_cost: None,
            unit: None,
            amount: None,
            rules: Vec::new(),
            tiers: None,
            time_windows: vec![time_window("09:00", "12:00", None, Some(9e-6), None)],
            addons: Vec::new(),
            video_input_token: None,
            video_output_token: None,
        };
        let unchanged = apply_time_window(&base, None);
        assert_eq!(unchanged.input_token, Some(1e-6));
        assert_eq!(unchanged.time_windows.len(), 1);
    }

    fn token_priced_call(
        instance: &str,
        input_token: f64,
        output_token: f64,
    ) -> ResolvedProviderCall {
        let mut call = call(instance);
        call.pricing = ResolvedPricing {
            source: PricingSource::ProviderBasis,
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
                input_token: Some(input_token),
                output_token: Some(output_token),
                cache_input_token: None,
                estimated_cost: Some(999.0),
                unit: None,
                amount: None,
                rules: Vec::new(),
                tiers: None,

                time_windows: Vec::new(),
                addons: Vec::new(),
                video_input_token: None,
                video_output_token: None,
            }),
            matched_amount: None,
            estimated_cost: Some(buckyos_api::Money::new(777.0, "USD")),
            basis: None,
        };
        call
    }

    fn unit_priced_call(instance: &str, amount: f64) -> ResolvedProviderCall {
        let mut call = call(instance);
        call.pricing = ResolvedPricing {
            source: PricingSource::ProviderBasis,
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
                currency: "CNY".into(),
                input_token: None,
                output_token: None,
                cache_input_token: None,
                estimated_cost: None,
                unit: Some(PricingUnit::Request),
                amount: Some(amount),
                rules: Vec::new(),
                tiers: None,

                time_windows: Vec::new(),
                addons: Vec::new(),
                video_input_token: None,
                video_output_token: None,
            }),
            matched_amount: None,
            estimated_cost: None,
            basis: None,
        };
        call
    }

    fn token_usage(input_tokens: u64, output_tokens: u64) -> AiUsage {
        AiUsage {
            input_tokens: Some(input_tokens),
            output_tokens: Some(output_tokens),
            ..Default::default()
        }
    }

    fn input_tiers(mode: TierMode) -> PricingTiers {
        PricingTiers {
            dimension: TierDimension::InputTokens,
            mode,
            steps: vec![
                PricingTierStep {
                    cache_write_input_token: None,
                    cache_write_1h_input_token: None,
                    audio_input_token: None,
                    image_input_token: None,
                    audio_output_token: None,
                    image_output_token: None,
                    up_to: Some(32 * 1024),
                    input_token: Some(6e-6),
                    output_token: Some(24e-6),
                    cache_input_token: None,
                    amount: None,
                    unit: None,
                    video_input_token: None,
                    video_output_token: None,
                },
                PricingTierStep {
                    cache_write_input_token: None,
                    cache_write_1h_input_token: None,
                    audio_input_token: None,
                    image_input_token: None,
                    audio_output_token: None,
                    image_output_token: None,
                    up_to: None,
                    input_token: Some(8e-6),
                    output_token: Some(28e-6),
                    cache_input_token: None,
                    amount: None,
                    unit: None,
                    video_input_token: None,
                    video_output_token: None,
                },
            ],
        }
    }

    #[test]
    fn request_priced_call_settles_without_matched_amount() {
        // Regression: `matched_amount` is always None on the provider-inventory path, which
        // used to make every per-request / per-image / per-second price settle to zero.
        let call = unit_priced_call("instance", 0.1);
        let pinned = PinnedPricingSnapshot::from_call(&call).unwrap().unwrap();
        assert_eq!(
            pinned.basis,
            PinnedPricingBasis::Units {
                unit: PricingUnit::Request,
                amount: 0.1,
                addons: Vec::new(),
            }
        );
        let cost = pinned
            .completion_cost(&AiUsage::request_units(1))
            .expect("request usage");
        assert!((cost.amount - 0.1).abs() < 1e-12);
        assert_eq!(cost.currency, "CNY");
    }

    #[test]
    fn tiered_volume_reprices_the_whole_quantity() {
        let pricing = PinnedPricingSnapshot {
            currency: "CNY".into(),
            basis: PinnedPricingBasis::Tokens {
                cache_write_input_token: None,
                cache_write_1h_input_token: None,
                audio_input_token: None,
                image_input_token: None,
                audio_output_token: None,
                image_output_token: None,
                input_token: Some(6e-6),
                cache_input_token: None,
                output_token: Some(24e-6),
                tiers: Some(input_tiers(TierMode::Volume)),
                addons: Vec::new(),
                video_input_token: None,
                video_output_token: None,
            },
        };
        let below = pricing.completion_cost(&token_usage(1_000, 1_000)).unwrap();
        assert!((below.amount - (1_000.0 * 6e-6 + 1_000.0 * 24e-6)).abs() < 1e-12);
        // 40K input crosses into the second step; the entire input is repriced at 8.
        let above = pricing
            .completion_cost(&token_usage(40_000, 1_000))
            .unwrap();
        assert!((above.amount - (40_000.0 * 8e-6 + 1_000.0 * 28e-6)).abs() < 1e-12);
    }

    #[test]
    fn tiered_graduated_walks_each_step() {
        let pricing = PinnedPricingSnapshot {
            currency: "CNY".into(),
            basis: PinnedPricingBasis::Tokens {
                cache_write_input_token: None,
                cache_write_1h_input_token: None,
                audio_input_token: None,
                image_input_token: None,
                audio_output_token: None,
                image_output_token: None,
                input_token: Some(6e-6),
                cache_input_token: None,
                output_token: Some(24e-6),
                tiers: Some(input_tiers(TierMode::Graduated)),
                addons: Vec::new(),
                video_input_token: None,
                video_output_token: None,
            },
        };
        let cost = pricing.completion_cost(&token_usage(40_000, 0)).unwrap();
        let expected = 32_768.0 * 6e-6 + (40_000.0 - 32_768.0) * 8e-6;
        assert!((cost.amount - expected).abs() < 1e-12, "{}", cost.amount);
    }

    #[test]
    fn tier_boundary_is_exclusive() {
        let pricing = PinnedPricingSnapshot {
            currency: "CNY".into(),
            basis: PinnedPricingBasis::Tokens {
                cache_write_input_token: None,
                cache_write_1h_input_token: None,
                audio_input_token: None,
                image_input_token: None,
                audio_output_token: None,
                image_output_token: None,
                input_token: Some(6e-6),
                cache_input_token: None,
                output_token: Some(24e-6),
                tiers: Some(input_tiers(TierMode::Volume)),
                addons: Vec::new(),
                video_input_token: None,
                video_output_token: None,
            },
        };
        let boundary = 32 * 1024;
        let just_below = pricing
            .completion_cost(&token_usage(boundary - 1, 0))
            .unwrap();
        assert!((just_below.amount - ((boundary - 1) as f64 * 6e-6)).abs() < 1e-12);
        let at_boundary = pricing.completion_cost(&token_usage(boundary, 0)).unwrap();
        assert!((at_boundary.amount - (boundary as f64 * 8e-6)).abs() < 1e-12);
    }

    /// An attempt that reported usage has already been charged upstream, so it
    /// is neither retried nor moved to another Provider.
    #[test]
    fn a_failure_that_reported_usage_is_neither_retried_nor_failed_over() {
        let plain = ProtocolError::new(
            crate::error::ProtocolErrorKind::Transport,
            "transport failed",
        );
        let billed = plain.clone().with_usage(Some(buckyos_api::AiUsage {
            total_tokens: Some(7),
            reported_cost: Some(0.25),
            ..Default::default()
        }));
        let without_usage = ProviderStartFailure::after_accept(plain).for_api(ApiType::AudioMusic);
        let with_usage = ProviderStartFailure::after_accept(billed).for_api(ApiType::AudioMusic);
        assert!(
            without_usage.retryable,
            "a transport failure without usage keeps its failover policy"
        );
        assert!(!with_usage.retryable);
        assert!(!with_usage.retry_same_model);
    }

    #[test]
    fn pinned_pricing_uses_cached_input_rate_and_provider_reported_cost_wins() {
        let pricing = PinnedPricingSnapshot {
            currency: "USD".into(),
            basis: PinnedPricingBasis::Tokens {
                cache_write_input_token: None,
                cache_write_1h_input_token: None,
                audio_input_token: None,
                image_input_token: None,
                audio_output_token: None,
                image_output_token: None,
                input_token: Some(0.01),
                cache_input_token: Some(0.001),
                output_token: Some(0.02),
                tiers: None,
                addons: Vec::new(),
                video_input_token: None,
                video_output_token: None,
            },
        };
        let usage = AiUsage {
            input_tokens: Some(100),
            output_tokens: Some(10),
            cache_read_input_tokens: Some(40),
            ..AiUsage::default()
        };
        assert!((pricing.completion_cost(&usage).unwrap().amount - 0.84).abs() < 1e-12);

        let output = ProtocolOutput {
            value: json!({}),
            usage: Some(AiUsage {
                cost: Some(AiCost {
                    amount: 0.25,
                    currency: "USD".into(),
                }),
                ..usage
            }),
            artifacts: Vec::new(),
        };
        let providers = FakeProviders::default();
        let binding =
            PinnedProviderTask::from_call(1, &token_priced_call("primary", 1.0, 1.0)).unwrap();
        assert_eq!(
            providers.completion_cost(&binding, &output).unwrap().amount,
            0.25
        );
    }

    fn test_attribution() -> AiccAttribution {
        AiccAttribution {
            user_id: "user-1".into(),
            app_id: Some("app-1".into()),
            operator_id: Some("user-1".into()),
            caller: "app:app-1@user-1".into(),
            mode: buckyos_api::AiccAttributionMode::Direct,
            run_ref: None,
        }
    }

    #[test]
    fn task_actor_uses_authenticated_instance_independently_of_billing_app() {
        let mut attribution = test_attribution();
        attribution.caller = "app:app-1@other-owner".into();
        let actor = task_actor("user-1", Some(&attribution), Some("app-1")).unwrap();
        assert_eq!(actor.user_id, "user-1");
        assert_eq!(actor.app_instance_id.as_deref(), Some("app-1@other-owner"));
        assert_eq!(
            actor.auth_target().unwrap().canonical_key(),
            attribution.caller
        );

        attribution.caller = "system:aicc".into();
        let actor = task_actor("user-1", Some(&attribution), Some("app-1")).unwrap();
        assert_eq!(actor, ActorRef::new("user-1", "system:aicc"));
        assert_eq!(
            task_actor("user-1", None, Some("system:aicc")).unwrap(),
            actor
        );
        assert!(task_actor("user-1", None, Some("app-1")).is_err());
    }

    fn request(primary: ResolvedProviderCall) -> ExecutionRequest {
        ExecutionRequest {
            tenant_id: "tenant-1".into(),
            user_id: "user-1".into(),
            caller_app_id: Some("app-1".into()),
            attribution: Some(test_attribution()),
            principal: None,
            trace_id: Some("trace-1".into()),
            request_model: "smart-chat".into(),
            idempotency_key: "idem-1".into(),
            canonical_body: json!({"exact_model": primary.exact_model, "prompt": "hello", "idempotency_key": "idem-1"}),
            parent_task_id: None,
            runtime_generation: 7,
            primary,
            fallback: None,
            now_ms: 1_000,
            idempotency_window_ms: None,
        }
    }

    /// A usecase policy that hands out one prepared backup call.
    struct FixedFallback {
        call: Mutex<Option<ResolvedProviderCall>>,
        reasons: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl UnavailableFallback for FixedFallback {
        async fn backup(
            &self,
            failed: &ResolvedProviderCall,
            reason: &str,
        ) -> Result<Option<ResolvedProviderCall>, AiccError> {
            self.reasons
                .lock()
                .unwrap()
                .push(format!("{}:{reason}", failed.exact_model));
            Ok(self.call.lock().unwrap().take().map(|mut call| {
                call.fallback_from = Some(failed.exact_model.clone());
                call
            }))
        }
    }

    fn fallback_to(call: ResolvedProviderCall) -> Option<Arc<dyn UnavailableFallback>> {
        Some(Arc::new(FixedFallback {
            call: Mutex::new(Some(call)),
            reasons: Mutex::new(Vec::new()),
        }))
    }

    #[test]
    fn narration_for_a_personal_voice_is_not_stored_in_the_task() {
        let body = json!({
            "exact_model": "qwen3-tts@local",
            "text": "ろうそくを吹き消すと、みんなが拍手しました。",
            "voice": {"voice_ref": "vref_0123456789abcdef0123456789abcdef", "language": "ja-JP"}
        });
        let fingerprint = canonical_body_fingerprint(&body).unwrap();
        let TaskRequestView::Summary(summary) = task_request_view(body.clone(), &fingerprint) else {
            panic!("a personal-voice request is summarized");
        };
        let stored = summary.to_string();
        assert!(!stored.contains("ろうそく"), "{stored}");
        assert_eq!(summary["params"]["text"], json!("<22 characters withheld>"));
        assert_eq!(summary["fingerprint"], json!(fingerprint));
        // Deterministic, so the TaskMgr replay digest still matches.
        assert_eq!(
            task_request_view(body.clone(), &fingerprint),
            TaskRequestView::Summary(summary)
        );
        let preset = json!({"exact_model": "tts@cloud", "text": "hello", "voice": {"language": "en"}});
        let fingerprint = canonical_body_fingerprint(&preset).unwrap();
        assert_eq!(
            task_request_view(preset.clone(), &fingerprint),
            TaskRequestView::Inline(preset)
        );
    }

    fn large_canonical_body(exact_model: &str) -> Value {
        json!({
            "exact_model": exact_model,
            "idempotency_key": "idem-large",
            "max_output_tokens": 4096,
            "stream": false,
            "response_format": {"type": "json_schema", "schema": {"type": "object"}},
            "stop": ["<<end>>"],
            "messages": [
                {"role": "system", "content": [{"type": "text", "text": "be brief"}]},
                {"role": "user", "content": [{"type": "text", "text": "x".repeat(600 * 1024)}]},
                {"role": "assistant", "content": [
                    {"type": "text", "text": "y".repeat(600 * 1024)},
                    {
                        "type": "provider_state",
                        "source": {
                            "provider_profile_id": "openai",
                            "adapter_type": "openai-responses",
                            "origin_provider": "openai",
                            "origin_model": "m",
                        },
                        "provider": "openai",
                        "value": {"blob": "z".repeat(64 * 1024)},
                    },
                ]},
                {"role": "user", "content": [{"type": "text", "text": "done?"}]},
            ],
            "tools": [
                {"name": "read_file", "description": "r", "input_schema": {"type": "object"}},
                {"type": "function", "function": {"name": "write_file", "parameters": {}}},
            ],
        })
    }

    #[test]
    fn task_request_view_keeps_small_requests_verbatim() {
        let body = json!({"exact_model": "m@p", "messages": [{"role": "user", "content": [
            {"type": "text", "text": "hi"},
            {"type": "image", "source": {"kind": "named_object", "obj_id": "chunk:123456"}},
            {"type": "tool_use", "args": {"data_base64": "field name only", "url": "label"}}
        ]}]});
        let fingerprint = canonical_body_fingerprint(&body).unwrap();
        assert_eq!(
            task_request_view(body.clone(), &fingerprint),
            TaskRequestView::Inline(body)
        );
    }

    #[test]
    fn task_request_view_summarizes_large_requests_deterministically() {
        let body = large_canonical_body("m@p");
        let bytes = serde_json::to_vec(&body).unwrap().len();
        assert!(bytes > super::MAX_TASK_REQUEST_INLINE_BYTES);
        let fingerprint = canonical_body_fingerprint(&body).unwrap();
        let TaskRequestView::Summary(summary) = task_request_view(body.clone(), &fingerprint)
        else {
            panic!("large request must be summarized");
        };
        assert_eq!(summary["bytes"], bytes);
        assert_eq!(summary["fingerprint"], fingerprint);
        assert_eq!(summary["messages"]["count"], 4);
        assert_eq!(summary["messages"]["by_role"]["user"], 2);
        assert_eq!(summary["messages"]["by_role"]["assistant"], 1);
        assert_eq!(summary["messages"]["by_role"]["system"], 1);
        assert_eq!(summary["tools"], json!(["read_file", "write_file"]));
        assert_eq!(summary["params"]["exact_model"], "m@p");
        assert_eq!(summary["params"]["max_output_tokens"], 4096);
        assert_eq!(summary["params"]["stream"], false);
        assert_eq!(summary["params"]["response_format"], "<object with 2 keys>");
        assert_eq!(summary["params"]["stop"], "<array of 1>");
        assert!(summary["params"].get("messages").is_none());
        let provider_state = &body["messages"][2]["content"][1];
        assert_eq!(
            summary["provider_state_bytes"],
            serde_json::to_vec(provider_state).unwrap().len()
        );
        let serialized = serde_json::to_string(&summary).unwrap();
        assert!(!serialized.contains("xxxxxxxx"));
        assert!(!serialized.contains("zzzzzzzz"));
        assert!(serialized.len() < 4 * 1024, "summary is {} bytes", serialized.len());
        // Same request → identical summary, so TaskMgr's idempotent replay
        // (`input_digest`) agrees with the engine's `body_fingerprint`.
        assert_eq!(
            task_request_view(body.clone(), &fingerprint),
            task_request_view(body, &fingerprint)
        );
    }

    #[test]
    fn task_request_summary_counts_no_provider_state_as_zero() {
        let mut body = large_canonical_body("m@p");
        body["messages"][2]["content"].as_array_mut().unwrap().pop();
        let fingerprint = canonical_body_fingerprint(&body).unwrap();
        let TaskRequestView::Summary(summary) = task_request_view(body, &fingerprint) else {
            panic!("large request must be summarized");
        };
        assert_eq!(summary["provider_state_bytes"], 0);
    }

    #[tokio::test]
    async fn execute_hands_the_body_fingerprint_to_the_task_spec() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Immediate(output("ok"))));
        let (engine, _, tasks, _) = make_engine(providers);
        let mut req = request(call("primary"));
        req.idempotency_key = "idem-large".into();
        req.canonical_body = large_canonical_body(&req.primary.exact_model);
        assert!(
            serde_json::to_vec(&req.canonical_body).unwrap().len()
                > buckyos_http_server::DEFAULT_MAX_RPC_BODY_SIZE
        );
        let expected = canonical_body_fingerprint(&req.canonical_body).unwrap();
        let receipt = engine.execute(req).await.unwrap();
        assert_eq!(receipt.state, ExecutionState::Succeeded);
        let specs = tasks.specs.lock().unwrap();
        assert_eq!(specs.len(), 1);
        let TaskRequestView::Summary(summary) = &specs[0].input else {
            panic!("only the summary should reach Task Manager");
        };
        assert_eq!(summary["fingerprint"], expected);
    }

    pub(crate) fn pending_chat(
        storage: Arc<crate::storage::AiccStorage>,
        tenant_id: &str,
        caller: AiccAttribution,
    ) -> (ExecutionEngine, ExecutionRequest) {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Pending);
        let engine = ExecutionEngine::new(
            storage.clone(),
            Arc::new(MemoryTasks::default()),
            providers,
            storage,
        );
        let mut req = request(call("primary"));
        req.tenant_id = tenant_id.into();
        req.user_id = caller.user_id.clone();
        req.caller_app_id = caller.app_id.clone();
        req.attribution = Some(caller);
        (engine, req)
    }

    fn make_engine(
        providers: Arc<FakeProviders>,
    ) -> (
        ExecutionEngine,
        Arc<MemoryStore>,
        Arc<MemoryTasks>,
        Arc<MemoryUsage>,
    ) {
        let store = Arc::new(MemoryStore::default());
        let tasks = Arc::new(MemoryTasks::default());
        let usage = Arc::new(MemoryUsage::default());
        (
            ExecutionEngine::new(store.clone(), tasks.clone(), providers, usage.clone()),
            store,
            tasks,
            usage,
        )
    }

    #[tokio::test]
    async fn llm_logs_include_canonical_input_and_final_output_without_replay_duplicates() {
        init_llm_test_logger();
        for mode in ["immediate", "stream"] {
            let trace_id = format!("llm-log-test-{mode}");
            let mut final_output = output("done");
            final_output.value = json!({
                "message": {"role": "assistant", "content": [{"type": "text", "text": "done"}]},
                "tool_calls": [],
                "finish_reason": "stop",
            });
            let execution = if mode == "stream" {
                ProviderExecution::Stream(ProtocolStream {
                    events: Box::pin(stream::iter(vec![
                        Ok(ProtocolEvent::Delta(json!({"text": "partial"}))),
                        Ok(ProtocolEvent::Progress(json!({"tokens_generated": 1}))),
                        Ok(ProtocolEvent::Final(final_output)),
                    ])),
                })
            } else {
                ProviderExecution::Immediate(final_output)
            };
            let providers = Arc::new(FakeProviders::default());
            providers
                .plans
                .lock()
                .unwrap()
                .push_back(StartPlan::Success(execution));
            *providers.completion_cost.lock().unwrap() = Some(AiCost {
                amount: 0.25,
                currency: "USD".into(),
            });
            let (engine, _, _, _) = make_engine(providers.clone());
            let make_request = || {
                let mut req = request(call("primary"));
                req.trace_id = Some(trace_id.clone());
                let AiccCall::ChatCompletionsCreate(chat) =
                    &mut req.primary.input.canonical_request
                else {
                    unreachable!();
                };
                chat.messages = vec![buckyos_api::AiMessage::text(
                    buckyos_api::AiRole::User,
                    "hello",
                )];
                req.canonical_body = req.primary.input.canonical_request.to_params().unwrap();
                req
            };
            let (first, replay) = tokio::join!(
                engine.execute(make_request()),
                engine.execute(make_request()),
            );
            assert_eq!(first.unwrap().task_id, replay.unwrap().task_id);
            engine.execute(make_request()).await.unwrap();
            let events = llm_log_events(&trace_id);
            assert_eq!(
                events
                    .iter()
                    .map(|(kind, _)| kind.as_str())
                    .collect::<Vec<_>>(),
                ["aicc.llm.input", "aicc.llm.output"]
            );
            let input = &events[0].1;
            let result = &events[1].1;
            assert_eq!(input["task_id"], result["task_id"]);
            assert_eq!(input["tenant_id"], "tenant-1");
            assert_eq!(input["caller_app_id"], "app-1");
            assert_eq!(input["request_model"], "smart-chat");
            assert!(input["request_bytes"].as_u64().unwrap() > 0);
            assert_eq!(
                input["request"]["messages"][0]["content"][0]["text"],
                "hello"
            );
            assert_eq!(result["provider_instance_name"], "primary");
            assert_eq!(result["exact_model"], "model@primary");
            assert_eq!(result["provider"], "fake");
            assert_eq!(result["response"]["message"]["content"][0]["text"], "done");
            assert_eq!(result["response"]["status"], "succeeded");
            assert_eq!(result["response"]["usage"]["total_tokens"], 3);
            assert_eq!(result["response"]["cost"]["amount"], 0.25);
            let encoded = serde_json::to_string(&events).unwrap();
            assert!(!encoded.contains("credential-1"));
            assert!(!encoded.contains("secret"));
            assert_eq!(providers.starts.lock().unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn llm_logs_capture_start_and_stream_failures_once() {
        init_llm_test_logger();
        for mode in ["start", "stream"] {
            let trace_id = format!("llm-log-test-error-{mode}");
            let error =
                ProtocolError::new(ProtocolErrorKind::Authentication, "provider denied request");
            let plan = if mode == "stream" {
                StartPlan::Success(ProviderExecution::Stream(ProtocolStream {
                    events: Box::pin(stream::iter(vec![Err(error)])),
                }))
            } else {
                StartPlan::Failure(ProviderStartFailure::before_accept(error, false))
            };
            let providers = Arc::new(FakeProviders::default());
            providers.plans.lock().unwrap().push_back(plan);
            let (engine, _, _, _) = make_engine(providers);
            let mut req = request(call("primary"));
            req.trace_id = Some(trace_id.clone());
            let receipt = engine.execute(req).await.unwrap();
            assert_eq!(receipt.state, ExecutionState::Failed);
            engine
                .finish_failure(&receipt.task_id, receipt.error.unwrap())
                .await
                .unwrap();
            let events = llm_log_events(&trace_id);
            assert_eq!(
                events
                    .iter()
                    .map(|(kind, _)| kind.as_str())
                    .collect::<Vec<_>>(),
                ["aicc.llm.input", "aicc.llm.error"]
            );
            assert_eq!(events[1].1["task_id"], events[0].1["task_id"]);
            assert_eq!(
                events[1].1["error"],
                json!({"code": "provider_error", "retriable": false})
            );
            assert!(!events[1].1.to_string().contains("provider denied request"));
            assert_eq!(
                events[1].1["provider_instance_name"],
                if mode == "stream" {
                    json!("primary")
                } else {
                    Value::Null
                }
            );
        }
    }

    #[tokio::test]
    async fn dropped_provider_start_fails_locally_without_resubmitting() {
        let providers = Arc::new(FakeProviders::default());
        providers.plans.lock().unwrap().push_back(StartPlan::Pending);
        let (engine, store, tasks, usage) = make_engine(providers.clone());
        let running = engine.clone();
        let execution = tokio::spawn(async move {running.execute(request(call("primary"))).await});
        tokio::time::timeout(Duration::from_secs(1), async {
            while providers.starts.lock().unwrap().is_empty() { tokio::task::yield_now().await; }
        }).await.unwrap();
        let task_id = store.tasks.lock().unwrap().keys().next().unwrap().clone();
        execution.abort();
        let _ = execution.await;
        tokio::time::timeout(Duration::from_secs(1), async {
            while tasks.failed.lock().unwrap().is_empty() { tokio::task::yield_now().await; }
        }).await.unwrap();
        let record = store.get_task(&task_id).await.unwrap().unwrap();
        assert_eq!(record.state, ExecutionState::Failed);
        assert!(!record.error.unwrap().retriable);
        assert!(engine.active.lock().unwrap().is_empty());
        assert_eq!(providers.starts.lock().unwrap().len(), 1);
        assert!(usage.writes.lock().unwrap().is_empty());
    }

    #[test]
    fn fingerprint_is_key_order_independent_and_excludes_idempotency_key() {
        let left = json!({"b": [2, {"z": true, "a": 1}], "a": 1, "idempotency_key": "x"});
        let right = json!({"a": 1, "b": [2, {"a": 1, "z": true}], "idempotency_key": "y"});
        assert_eq!(
            canonical_body_fingerprint(&left).unwrap(),
            canonical_body_fingerprint(&right).unwrap()
        );
    }

    #[test]
    fn all_provider_task_states_have_one_canonical_execution_state() {
        assert_eq!(
            ExecutionState::from(NativeTaskState::Submitted),
            ExecutionState::Submitted
        );
        assert_eq!(
            ExecutionState::from(NativeTaskState::Queued),
            ExecutionState::Queued
        );
        assert_eq!(
            ExecutionState::from(NativeTaskState::Running),
            ExecutionState::Running
        );
        assert_eq!(
            ExecutionState::from(NativeTaskState::Succeeded),
            ExecutionState::Succeeded
        );
        assert_eq!(
            ExecutionState::from(NativeTaskState::Failed),
            ExecutionState::Failed
        );
        assert_eq!(
            ExecutionState::from(NativeTaskState::Cancelled),
            ExecutionState::Cancelled
        );
    }

    #[tokio::test]
    async fn decision_failover_preserves_api_and_writes_only_successful_usage() {
        init_llm_test_logger();
        let providers = Arc::new(FakeProviders::default());
        providers.plans.lock().unwrap().extend([
            StartPlan::Failure(ProviderStartFailure::before_accept(
                ProtocolError::new(ProtocolErrorKind::Transport, "unavailable"),
                true,
            )),
            StartPlan::Failure(ProviderStartFailure::before_accept(
                ProtocolError::new(ProtocolErrorKind::Transport, "unavailable"),
                true,
            )),
            StartPlan::Success(ProviderExecution::Immediate(ProtocolOutput {
                value: json!({"answers":[{"id":"q","type":"boolean","probability_true":0.9}]}),
                usage: Some(token_usage(10, 5)),
                artifacts: Vec::new(),
            })),
        ]);
        let decision_call = |provider| {
            let mut resolved = token_priced_call(provider, 4.2e-8, 0.0);
            resolved.api_type = ApiType::Decision;
            resolved.method = "decision.evaluate".into();
            resolved.operation = "systemone.evaluate".into();
            resolved.input.canonical_request =
                buckyos_api::AiccCall::DecisionEvaluate(buckyos_api::DecisionEvaluateRequest::new(
                    resolved.exact_model.clone(),
                    json!("state"),
                    vec![buckyos_api::DecisionQuestion::Boolean {
                        id: "q".into(),
                        instructions: json!("Test"),
                        criteria: None,
                    }],
                ));
            resolved
        };
        let mut req = request(decision_call("primary"));
        req.trace_id = Some("llm-log-test-decision".into());
        req.request_model = "decision".into();
        req.canonical_body = req.primary.input.canonical_request.to_params().unwrap();
        req.fallback = fallback_to(decision_call("backup"));
        let (engine, _, _, usage) = make_engine(providers.clone());
        assert_eq!(
            engine.execute(req).await.unwrap().state,
            ExecutionState::Succeeded
        );
        assert_eq!(
            providers.starts.lock().unwrap().as_slice(),
            ["model@primary", "model@primary", "model@backup"]
        );
        let writes = usage.writes.lock().unwrap();
        assert_eq!(writes.len(), 1);
        let completion = writes.values().next().unwrap();
        assert_eq!(completion.capability, "decision");
        assert_eq!(completion.provider_instance_name, "backup");
        assert_eq!(completion.usage.output_tokens, Some(5));
        assert!(llm_log_events("llm-log-test-decision").is_empty());
    }

    #[tokio::test]
    async fn decision_replay_preserves_output_tokens_and_charges_input_once() {
        let providers = Arc::new(FakeProviders::default());
        let mut primary = token_priced_call("primary", 4.2e-8, 0.0);
        primary.api_type = ApiType::Decision;
        primary.method = "decision.evaluate".into();
        primary.operation = "systemone.evaluate".into();
        let canonical = buckyos_api::DecisionEvaluateRequest::new(
            "model@primary",
            json!("shared state"),
            vec![buckyos_api::DecisionQuestion::Boolean {
                id: "q".into(),
                instructions: json!("Is it shared?"),
                criteria: None,
            }],
        );
        primary.input.canonical_request =
            buckyos_api::AiccCall::DecisionEvaluate(canonical.clone());
        let mut replay = request(primary.clone());
        replay.request_model = "decision".into();
        replay.canonical_body = serde_json::to_value(&canonical).unwrap();
        let mut execution = request(primary);
        execution.request_model = "decision".into();
        execution.canonical_body = serde_json::to_value(canonical).unwrap();
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Immediate(
                ProtocolOutput {
                    value: json!({"answers":[{"id":"q","type":"boolean","probability_true":0.9}]}),
                    usage: Some(token_usage(318, 72)),
                    artifacts: Vec::new(),
                },
            )));
        let (engine, _, _, usage) = make_engine(providers.clone());
        let first = engine.execute(execution).await.unwrap();
        assert_eq!(first.state, ExecutionState::Succeeded);
        assert_eq!(engine.execute(replay).await.unwrap(), first);
        assert_eq!(providers.starts.lock().unwrap().len(), 1);
        let writes = usage.writes.lock().unwrap();
        assert_eq!(writes.len(), 1);
        let completion = writes.values().next().unwrap();
        assert_eq!(completion.capability, "decision");
        assert_eq!(completion.method, "decision.evaluate");
        assert_eq!(completion.usage.output_tokens, Some(72));
        assert!(
            (completion.finance_snapshot.as_ref().unwrap().amount - 318.0 * 4.2e-8).abs() < 1e-12
        );
    }

    #[tokio::test]
    async fn immediate_and_idempotent_replay_write_usage_once() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Immediate(output(
                "ok",
            ))));
        *providers.completion_cost.lock().unwrap() = Some(AiCost {
            amount: 0.25,
            currency: "usd".into(),
        });
        let (engine, _, tasks, usage) = make_engine(providers.clone());
        let first = engine.execute(request(call("primary"))).await.unwrap();
        let replay = engine.execute(request(call("primary"))).await.unwrap();
        assert_eq!(first, replay);
        assert_eq!(first.state, ExecutionState::Succeeded);
        assert_eq!(providers.starts.lock().unwrap().len(), 1);
        let writes = usage.writes.lock().unwrap();
        assert_eq!(writes.len(), 1);
        let completion = writes.values().next().unwrap();
        assert_eq!(completion.event_id, usage_event_id("task-1"));
        assert_eq!(completion.tenant_id, "tenant-1");
        assert_eq!(completion.user_id, "user-1");
        assert_eq!(completion.caller_app_id.as_deref(), Some("app-1"));
        assert_eq!(completion.trace_id.as_deref(), Some("trace-1"));
        assert_eq!(completion.method, "chat.completions.create");
        assert_eq!(completion.capability, "llm");
        assert_eq!(completion.request_model, "smart-chat");
        assert_eq!(completion.provider_instance_name, "primary");
        assert_eq!(completion.provider_model, "model@primary");
        assert_eq!(
            completion.finance_snapshot,
            Some(AiCost {
                amount: 0.25,
                currency: "USD".into(),
            })
        );
        assert!(completion.completed_at_ms > 0);
        let encoded = serde_json::to_value(completion).unwrap();
        let decoded: UsageCompletion = serde_json::from_value(encoded).unwrap();
        assert_eq!(&decoded, completion);
        let specs = tasks.specs.lock().unwrap();
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].trace_id.as_deref(), Some("trace-1"));
        assert_eq!(specs[0].creator.app_id, "app:app-1@user-1");
        assert_eq!(
            specs[0].creator.app_instance_id.as_deref(),
            Some("app-1@user-1")
        );
        drop(specs);
        let events = tasks.events.lock().unwrap();
        assert!(!events.is_empty());
        assert!(events.iter().all(|(_, _, data)| {
            data.pointer("/request/trace_id").and_then(Value::as_str) == Some("trace-1")
        }));
        assert_eq!(tasks.completed.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn taskmgr_commit_failure_keeps_execution_recoverable() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Immediate(output(
                "ok",
            ))));
        let (engine, store, tasks, usage) = make_engine(providers.clone());
        *tasks.commit_error.lock().unwrap() = Some(aicc_error(
            AiccErrorCode::InternalError,
            "taskmgr unavailable",
            true,
        ));

        let error = engine.execute(request(call("primary"))).await.unwrap_err();
        assert_eq!(error.message, "taskmgr unavailable");
        let record = store.get_task("task-1").await.unwrap().unwrap();
        assert_eq!(record.state, ExecutionState::Running);
        assert!(record.output.is_some());
        assert_eq!(store.recoverable().await.unwrap().len(), 1);
        assert_eq!(usage.writes.lock().unwrap().len(), 1);
        assert!(tasks.completed.lock().unwrap().is_empty());

        *tasks.commit_error.lock().unwrap() = None;
        let receipts = engine.recover().await.unwrap();
        assert_eq!(receipts[0].state, ExecutionState::Succeeded);
        assert_eq!(providers.starts.lock().unwrap().len(), 1);
        assert_eq!(tasks.completed.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn oversized_result_fails_before_usage_or_staging() {
        let providers = Arc::new(FakeProviders::default());
        let text = "x".repeat(MAX_TASK_RESULT_PAYLOAD_BYTES);
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Immediate(output(
                &text,
            ))));
        let (engine, store, tasks, usage) = make_engine(providers);

        let receipt = engine.execute(request(call("primary"))).await.unwrap();

        assert_eq!(receipt.state, ExecutionState::Failed);
        let error = receipt.error.unwrap();
        assert_eq!(
            error.message,
            "AICC result exceeds the TaskMgr payload limit"
        );
        assert!(error.retriable);
        let details = error.details.unwrap();
        assert!(
            details["serialized_bytes"].as_u64().unwrap() > MAX_TASK_RESULT_PAYLOAD_BYTES as u64
        );
        assert_eq!(details["output_tokens"], 1);
        assert!(usage.writes.lock().unwrap().is_empty());
        assert!(store
            .get_task("task-1")
            .await
            .unwrap()
            .unwrap()
            .output
            .is_none());
        assert!(tasks.completed.lock().unwrap().is_empty());
        assert_eq!(tasks.failed.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn recovery_fails_legacy_oversized_staged_result_once() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Immediate(output(
                "ok",
            ))));
        let (engine, store, tasks, _) = make_engine(providers);
        *tasks.commit_error.lock().unwrap() = Some(aicc_error(
            AiccErrorCode::InternalError,
            "taskmgr unavailable",
            true,
        ));
        engine.execute(request(call("primary"))).await.unwrap_err();
        store
            .stage_output(
                "task-1",
                ExecutionOutput {
                    value: json!({"text": "x".repeat(MAX_TASK_RESULT_PAYLOAD_BYTES)}),
                    usage: AiUsage::default(),
                    cost: None,
                    artifacts: Vec::new(),
                },
            )
            .await
            .unwrap();
        *tasks.commit_error.lock().unwrap() = None;

        let receipts = engine.recover().await.unwrap();
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].state, ExecutionState::Failed);
        assert!(!receipts[0].error.as_ref().unwrap().retriable);
        assert_eq!(tasks.failed.lock().unwrap().len(), 1);
        assert!(engine.recover().await.unwrap().is_empty());
        assert_eq!(tasks.failed.lock().unwrap().len(), 1);
    }

    #[test]
    fn video_tokens_and_token_add_ons_are_billed() {
        let pricing = |extra: serde_json::Value| {
            let mut value = json!({"currency": "USD", "input_token": 1e-6, "output_token": 2e-6});
            value.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let pricing: crate::catalog::Pricing = serde_json::from_value(value).unwrap();
            crate::catalog::validate_pricing("video", &pricing).unwrap();
            PinnedPricingSnapshot::from_pricing(&pricing, None, std::time::SystemTime::now())
                .unwrap()
                .unwrap()
        };
        let usage = AiUsage {
            input_tokens: Some(1000),
            output_tokens: Some(100),
            video_input_tokens: Some(600),
            request_units: Some(1),
            ..Default::default()
        };
        let cost = |snapshot: &PinnedPricingSnapshot| snapshot.completion_cost(&usage).unwrap().amount;
        // Without a video rate the video tokens stay in the text input.
        assert!((cost(&pricing(json!({}))) - (1000.0 * 1e-6 + 100.0 * 2e-6)).abs() < 1e-12);
        let priced = pricing(json!({"video_input_token": 5e-6, "addons": [{"unit": "request", "amount": 0.01}]}));
        assert!((cost(&priced) - (400.0 * 1e-6 + 600.0 * 5e-6 + 100.0 * 2e-6 + 0.01)).abs() < 1e-12);
        let mut no_requests = usage.clone();
        no_requests.request_units = None;
        assert!(priced.completion_cost(&no_requests).is_none());
    }

    #[tokio::test]
    async fn immediate_completion_uses_pinned_token_pricing() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Immediate(output(
                "priced-immediate",
            ))));
        let (engine, store, _, usage) = make_engine(providers);
        let receipt = engine
            .execute(request(token_priced_call("primary", 0.1, 0.2)))
            .await
            .unwrap();
        let completion = usage
            .writes
            .lock()
            .unwrap()
            .values()
            .next()
            .unwrap()
            .clone();
        assert_eq!(
            completion.finance_snapshot,
            Some(AiCost {
                amount: 0.4,
                currency: "USD".into(),
            })
        );
        assert!(store
            .get_task(&receipt.task_id)
            .await
            .unwrap()
            .unwrap()
            .binding
            .unwrap()
            .pricing
            .is_some());
    }

    #[tokio::test]
    async fn stream_completion_uses_pinned_token_pricing() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Stream(
                ProtocolStream {
                    events: Box::pin(stream::iter(vec![Ok(ProtocolEvent::Final(output(
                        "priced-stream",
                    )))])),
                },
            )));
        let (engine, _, _, usage) = make_engine(providers);
        engine
            .execute(request(token_priced_call("primary", 0.1, 0.2)))
            .await
            .unwrap();
        assert_eq!(
            usage
                .writes
                .lock()
                .unwrap()
                .values()
                .next()
                .unwrap()
                .finance_snapshot,
            Some(AiCost {
                amount: 0.4,
                currency: "USD".into(),
            })
        );
    }

    #[tokio::test]
    async fn concurrent_same_body_submission_executes_provider_once() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Immediate(output(
                "ok",
            ))));
        let (engine, _, _, usage) = make_engine(providers.clone());
        let (left, right) = tokio::join!(
            engine.execute(request(call("primary"))),
            engine.execute(request(call("primary")))
        );
        assert_eq!(left.unwrap().task_id, right.unwrap().task_id);
        assert_eq!(providers.starts.lock().unwrap().len(), 1);
        assert_eq!(usage.writes.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn same_scope_with_different_body_conflicts() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Immediate(output(
                "ok",
            ))));
        let (engine, _, _, _) = make_engine(providers);
        engine.execute(request(call("primary"))).await.unwrap();
        let mut conflict = request(call("primary"));
        conflict.canonical_body["prompt"] = json!("different");
        let error = engine.execute(conflict).await.unwrap_err();
        assert_eq!(error.code, AiccErrorCode::IdempotencyConflict);
    }

    #[tokio::test]
    async fn replay_returns_the_bound_task_before_routing_and_rejects_another_body() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Immediate(output(
                "ok",
            ))));
        let (engine, _, _, _) = make_engine(providers.clone());
        let original = request(call("primary"));
        let method = original.primary.method.clone();
        let exact_model = original.primary.exact_model.clone();
        let body = original.canonical_body.clone();
        assert!(engine
            .replay("tenant-1", &test_attribution(), &method, "idem-1", &body)
            .await
            .unwrap()
            .is_none());
        let receipt = engine.execute(original).await.unwrap();

        let (replayed, bound_model) = engine
            .replay("tenant-1", &test_attribution(), &method, "idem-1", &body)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(replayed.task_id, receipt.task_id);
        assert_eq!(replayed.state, ExecutionState::Succeeded);
        assert_eq!(bound_model.as_deref(), Some(exact_model.as_str()));
        assert_eq!(providers.starts.lock().unwrap().len(), 1);

        let mut different = body.clone();
        different["prompt"] = json!("different");
        let error = engine
            .replay(
                "tenant-1",
                &test_attribution(),
                &method,
                "idem-1",
                &different,
            )
            .await
            .unwrap_err();
        assert_eq!(error.code, AiccErrorCode::IdempotencyConflict);
        assert!(engine
            .replay("tenant-2", &test_attribution(), &method, "idem-1", &body)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn empty_user_is_rejected_before_task_or_provider_creation() {
        let providers = Arc::new(FakeProviders::default());
        let (engine, _, tasks, _) = make_engine(providers.clone());
        let mut request = request(call("primary"));
        request.user_id = " ".into();
        let error = engine.execute(request).await.unwrap_err();
        assert_eq!(error.code, AiccErrorCode::InvalidRequest);
        assert!(tasks.by_key.lock().unwrap().is_empty());
        assert!(providers.starts.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn empty_request_model_is_rejected_before_task_or_provider_creation() {
        let providers = Arc::new(FakeProviders::default());
        let (engine, _, tasks, _) = make_engine(providers.clone());
        let mut request = request(call("primary"));
        request.request_model = " ".into();
        let error = engine.execute(request).await.unwrap_err();
        assert_eq!(error.code, AiccErrorCode::InvalidRequest);
        assert!(tasks.by_key.lock().unwrap().is_empty());
        assert!(providers.starts.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn empty_trace_is_rejected_before_task_or_provider_creation() {
        let providers = Arc::new(FakeProviders::default());
        let (engine, _, tasks, _) = make_engine(providers.clone());
        let mut request = request(call("primary"));
        request.trace_id = Some(" ".into());
        let error = engine.execute(request).await.unwrap_err();
        assert_eq!(error.code, AiccErrorCode::InvalidRequest);
        assert!(tasks.by_key.lock().unwrap().is_empty());
        assert!(providers.starts.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn stream_progress_is_written_and_final_uses_common_completion() {
        let providers = Arc::new(FakeProviders::default());
        let events = vec![
            Ok(ProtocolEvent::Delta(json!({"partial_text": "a"}))),
            Ok(ProtocolEvent::Progress(json!({"tokens_generated": 1}))),
            Ok(ProtocolEvent::Final(output("ab"))),
        ];
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Stream(
                ProtocolStream {
                    events: Box::pin(stream::iter(events)),
                },
            )));
        let (engine, _, tasks, usage) = make_engine(providers);
        let receipt = engine.execute(request(call("primary"))).await.unwrap();
        assert_eq!(receipt.state, ExecutionState::Succeeded);
        assert_eq!(receipt.output.as_ref().unwrap().value["text"], "ab");
        let event_kinds = tasks
            .events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(_, _, data)| data.pointer("/progress/status")?.as_str())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        assert_eq!(event_kinds, ["submitted", "running", "delta", "progress"]);
        assert_eq!(usage.writes.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn sensitive_task_withholds_provider_echoes_on_retry_and_failure() {
        let providers = Arc::new(FakeProviders::default());
        providers.plans.lock().unwrap().extend([
            StartPlan::Failure(ProviderStartFailure::before_accept(
                ProtocolError::new(ProtocolErrorKind::Transport, "private-marker"),
                true,
            )),
            StartPlan::Success(ProviderExecution::Stream(ProtocolStream {
                events: Box::pin(stream::iter(vec![
                    Ok(ProtocolEvent::Progress(json!({"request": "private-marker"}))),
                    Ok(ProtocolEvent::Delta(json!({"provider_state": {"value": "private-marker"}}))),
                    Ok(ProtocolEvent::Delta(json!({"content": {"type": "provider_state", "value": "private-marker"}}))),
                    Ok(ProtocolEvent::Delta(json!({"type": "unknown", "value": "private-marker"}))),
                    Ok(ProtocolEvent::Delta(json!({"type": "text", "text": "answer", "raw": "private-marker"}))),
                    Ok(ProtocolEvent::Delta(json!({"index": 1, "content": {"type": "text", "text": "nested", "raw": "private-marker"}}))),
                    Err(ProtocolError::new(ProtocolErrorKind::Authentication, "private-marker")),
                ])),
            })),
        ]);
        let (engine, store, tasks, usage) = make_engine(providers.clone());
        let mut req = request(call("primary"));
        req.canonical_body = json!({
            "prompt": "private-marker",
            "image": {"kind": "base64", "mime": "image/jpeg", "data_base64": "/9j/2Q=="}
        });
        let receipt = engine.execute(req).await.unwrap();
        assert_eq!(receipt.state, ExecutionState::Failed);
        assert_eq!(providers.starts.lock().unwrap().len(), 2);
        assert!(usage.writes.lock().unwrap().is_empty());
        assert!(
            store
                .get_task(&receipt.task_id)
                .await
                .unwrap()
                .unwrap()
                .omit_task_input
        );
        assert!(matches!(
            tasks.specs.lock().unwrap()[0].input,
            TaskRequestView::Sensitive { .. }
        ));
        let events = serde_json::to_string(&*tasks.events.lock().unwrap()).unwrap();
        assert!(
            events.contains("same_model_retry")
                && events.contains("answer")
                && events.contains("nested")
        );
        assert!(!events.contains("private-marker"));
        let errors = tasks.failure_data.lock().unwrap();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].code, AiccErrorCode::ProviderError);
        assert!(!errors[0]
            .to_task_event_data()
            .to_string()
            .contains("private-marker"));
        assert!(receipt.error.unwrap().message.contains("private-marker"));
    }

    #[tokio::test]
    async fn sensitive_task_replays_without_resending_or_storing_text() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Immediate(output(
                "ok",
            ))));
        let (engine, _, tasks, usage) = make_engine(providers.clone());
        let mut req = request(call("primary"));
        req.canonical_body["task_options"] = json!({"omit_input": true});
        let mut body = req.canonical_body.clone();
        let method = req.primary.method.clone();
        let receipt = engine.execute(req).await.unwrap();
        assert!(matches!(
            tasks.specs.lock().unwrap()[0].input,
            TaskRequestView::Sensitive { .. }
        ));
        let (replay, _) = engine
            .replay("tenant-1", &test_attribution(), &method, "idem-1", &body)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(replay.task_id, receipt.task_id);
        assert_eq!(replay.output.unwrap().value["text"], "ok");
        body.as_object_mut().unwrap().remove("task_options");
        let conflict = engine
            .replay("tenant-1", &test_attribution(), &method, "idem-1", &body)
            .await
            .unwrap_err();
        assert_eq!(conflict.code, AiccErrorCode::IdempotencyConflict);
        assert_eq!(providers.starts.lock().unwrap().len(), 1);
        assert_eq!(usage.writes.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn stream_provider_error_fails_without_usage_completion() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Stream(
                ProtocolStream {
                    events: Box::pin(stream::iter(vec![
                        Ok(ProtocolEvent::Delta(json!({"partial_text": "a"}))),
                        Err(ProtocolError::new(
                            ProtocolErrorKind::Authentication,
                            "stream Provider rejected the request",
                        )),
                    ])),
                },
            )));
        let (engine, _, tasks, usage) = make_engine(providers);
        let receipt = engine.execute(request(call("primary"))).await.unwrap();
        assert_eq!(receipt.state, ExecutionState::Failed);
        let error = receipt.error.unwrap();
        assert_eq!(error.code, AiccErrorCode::ProviderError);
        assert_eq!(
            error.message,
            "provider primary: stream Provider rejected the request"
        );
        assert_eq!(error.details.unwrap()["provider_instance_name"], "primary");
        assert!(usage.writes.lock().unwrap().is_empty());
        assert_eq!(tasks.failed.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn interrupted_stream_without_final_fails_without_usage_completion() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Stream(
                ProtocolStream {
                    events: Box::pin(stream::iter(vec![Ok(ProtocolEvent::Delta(json!({
                        "partial_text": "incomplete"
                    })))])),
                },
            )));
        let (engine, _, tasks, usage) = make_engine(providers);
        let receipt = engine.execute(request(call("primary"))).await.unwrap();
        assert_eq!(receipt.state, ExecutionState::Failed);
        let error = receipt.error.unwrap();
        assert_eq!(error.code, AiccErrorCode::ProviderError);
        assert_eq!(
            error.message,
            "Provider stream ended without a final result"
        );
        assert!(usage.writes.lock().unwrap().is_empty());
        assert_eq!(tasks.failed.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn lookup_and_replay_enforce_the_authenticated_application() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Pending);
        let (engine, _, tasks, usage) = make_engine(providers.clone());
        let owner = test_attribution();
        let req = request(call("primary"));
        let method = req.primary.method.clone();
        let body = req.canonical_body.clone();
        let miss = engine
            .lookup("tenant-1", &owner, &method, "idem-1")
            .await
            .unwrap();
        assert_eq!(miss.state, InferenceState::NotFound);
        assert!(miss.task_id.is_none());
        assert!(tasks.specs.lock().unwrap().is_empty());
        assert!(!engine.cancel("tenant-1", &owner, "absent").await.unwrap());
        let mut running = Box::pin(engine.execute(req));
        assert!(futures_util::poll!(&mut running).is_pending());
        let task_id = engine
            .lookup("tenant-1", &owner, &method, "idem-1")
            .await
            .unwrap()
            .task_id
            .unwrap();
        assert_eq!(
            engine
                .lookup("tenant-2", &owner, &method, "idem-1")
                .await
                .unwrap(),
            miss
        );
        assert_eq!(
            engine
                .lookup("tenant-1", &owner, "images.generate", "idem-1")
                .await
                .unwrap(),
            miss
        );
        for (app, instance) in [("other", "app:other@user-1"), ("app-1", "app:app-1@other")] {
            let mut other = owner.clone();
            other.caller = instance.into();
            other.app_id = Some(app.into());
            assert_eq!(engine.lookup("tenant-1", &other, &method, "idem-1").await.unwrap(), miss);
            assert_eq!(
                engine.cancel("tenant-1", &other, &task_id).await.unwrap_err().code,
                AiccErrorCode::PolicyDenied
            );
            assert_eq!(
                engine
                    .replay("tenant-1", &other, &method, "idem-1", &body)
                    .await
                    .unwrap_err()
                    .code,
                AiccErrorCode::IdempotencyConflict
            );
            let mut duplicate = request(call("primary"));
            duplicate.caller_app_id = other.app_id.clone();
            duplicate.attribution = Some(other);
            assert_eq!(
                engine.execute(duplicate).await.unwrap_err().code,
                AiccErrorCode::IdempotencyConflict
            );
        }
        let (replay, _) = engine
            .replay("tenant-1", &owner, &method, "idem-1", &body)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(replay.task_id, task_id);
        assert!(engine.cancel("tenant-1", &owner, &task_id).await.unwrap());
        assert_eq!(running.await.unwrap().state, ExecutionState::Cancelled);
        assert_eq!(providers.starts.lock().unwrap().len(), 1);
        assert_eq!(tasks.cancelled.lock().unwrap().len(), 1);
        assert!(usage.writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn immediate_cancel_and_completion_preserve_the_winner_and_report_usage_once() {
        for cancel_first in [true, false] {
            let providers = Arc::new(FakeProviders::default());
            let (respond, response) = tokio::sync::oneshot::channel();
            providers
                .plans
                .lock()
                .unwrap()
                .push_back(StartPlan::SlowImmediate(response));
            let admission = Arc::new(FakeAdmission::default());
            let (engine, _, tasks, usage) = make_engine(providers.clone());
            let engine = engine.with_admission(admission.clone());
            let owner = test_attribution();
            let req = request(call("primary"));
            let method = req.primary.method.clone();
            let lookup = || engine.lookup("tenant-1", &owner, &method, "idem-1");
            let mut running = Box::pin(engine.execute(req));
            assert!(futures_util::poll!(&mut running).is_pending());
            let accepted = lookup().await.unwrap();
            assert_eq!(accepted.state, InferenceState::Submitted);
            assert_eq!(accepted.usage_status, InferenceUsageStatus::Unknown);
            assert_eq!(accepted.upstream_cancel, UpstreamCancelStatus::Unsupported);
            let task_id = accepted.task_id.unwrap();
            if cancel_first {
                assert!(engine.cancel("tenant-1", &owner, &task_id).await.unwrap());
                let cancelled = lookup().await.unwrap();
                assert_eq!(cancelled.state, InferenceState::Cancelled);
                assert_eq!(cancelled.usage_status, InferenceUsageStatus::Unknown);
                assert_eq!(cancelled.upstream_cancel, UpstreamCancelStatus::Unknown);
                assert!(cancelled.usage.is_none());
            }
            respond.send(output("move")).unwrap();
            let receipt = running.await.unwrap();
            assert!(!engine.cancel("tenant-1", &owner, &task_id).await.unwrap());
            let replay = engine.execute(request(call("primary"))).await.unwrap();
            assert_eq!(receipt, replay);
            let status = lookup().await.unwrap();
            if cancel_first {
                assert_eq!(receipt.state, ExecutionState::Cancelled);
                assert!(receipt.output.is_none());
                assert_eq!(status.state, InferenceState::Cancelled);
                assert!(tasks.completed.lock().unwrap().is_empty());
                assert_eq!(tasks.cancelled.lock().unwrap().len(), 1);
            } else {
                assert_eq!(receipt.state, ExecutionState::Succeeded);
                assert_eq!(status.state, InferenceState::Succeeded);
                assert_eq!(status.upstream_cancel, UpstreamCancelStatus::Ended);
                assert_eq!(tasks.completed.lock().unwrap().len(), 1);
                assert!(tasks.cancelled.lock().unwrap().is_empty());
            }
            assert_eq!(status.usage_status, InferenceUsageStatus::Reported);
            assert_eq!(status.usage.unwrap().total_tokens, Some(3));
            assert_eq!(providers.starts.lock().unwrap().len(), 1);
            assert_eq!(admission.settled.lock().unwrap().len(), 1);
            let writes = usage.writes.lock().unwrap();
            assert_eq!(writes.len(), 1);
            let billed = &writes[&usage_event_id(&task_id)];
            assert_eq!(billed.idempotency_key, "idem-1");
            assert_eq!(billed.usage.total_tokens, Some(3));
            assert_eq!(billed.subjects, ["type:user"]);
            assert_eq!(
                billed.credit,
                Some((1_500_000, buckyos_api::CreditChargeStatus::Charged))
            );
        }
    }

    #[tokio::test]
    async fn immediate_cancel_interrupts_first_response_or_retry_without_inventing_usage() {
        let retry = ProviderStartFailure::before_accept(
            ProtocolError::new(ProtocolErrorKind::Transport, "unavailable")
                .with_retry_after(Some(MAX_SAME_MODEL_RETRY_DELAY)),
            true,
        );
        for (plan, expected) in [
            (StartPlan::Pending, AttemptSettlement::Unknown),
            (StartPlan::Failure(retry), AttemptSettlement::Released),
        ] {
            let providers = Arc::new(FakeProviders::default());
            providers.plans.lock().unwrap().push_back(plan);
            let admission = Arc::new(FakeAdmission::default());
            let (engine, _, tasks, usage) = make_engine(providers.clone());
            let engine = engine.with_admission(admission.clone());
            let owner = test_attribution();
            let req = request(call("primary"));
            let method = req.primary.method.clone();
            let lookup = || engine.lookup("tenant-1", &owner, &method, "idem-1");
            let mut running = Box::pin(engine.execute(req));
            assert!(futures_util::poll!(&mut running).is_pending());
            let task_id = lookup().await.unwrap().task_id.unwrap();
            assert!(engine.cancel("tenant-1", &owner, &task_id).await.unwrap());
            let receipt = tokio::time::timeout(Duration::from_secs(1), running)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(receipt.state, ExecutionState::Cancelled);
            let status = lookup().await.unwrap();
            assert_eq!(status.usage_status, InferenceUsageStatus::Unknown);
            assert!(status.usage.is_none());
            assert_ne!(status.upstream_cancel, UpstreamCancelStatus::Stopped);
            assert_eq!(tasks.cancelled.lock().unwrap().len(), 1);
            assert!(tasks.failed.lock().unwrap().is_empty());
            assert!(providers.cancelled_ids.lock().unwrap().is_empty());
            assert_eq!(providers.starts.lock().unwrap().len(), 1);
            assert!(usage.writes.lock().unwrap().is_empty());
            assert_eq!(
                admission.settled.lock().unwrap().as_slice(),
                [(format!("{task_id}:0:1"), expected)]
            );
        }
    }

    #[tokio::test]
    async fn stream_cancel_stops_local_consumption_and_keeps_cancelled_terminal() {
        init_llm_test_logger();
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Stream(
                ProtocolStream {
                    events: Box::pin(stream::pending()),
                },
            )));
        let (engine, store, tasks, usage) = make_engine(providers);
        let engine = Arc::new(engine);
        let running_engine = engine.clone();
        let running = tokio::spawn(async move {
            let mut req = request(call("primary"));
            req.trace_id = Some("llm-log-test-cancel".into());
            req.canonical_body["task_options"] = json!({"omit_input": true});
            running_engine.execute(req).await.unwrap()
        });
        let task_id = loop {
            if let Some(task_id) = tasks.by_key.lock().unwrap().values().next() {
                break task_id.task_id.clone();
            }
            tokio::task::yield_now().await;
        };
        while store.get_task(&task_id).await.unwrap().is_none() {
            tokio::task::yield_now().await;
        }
        assert!(engine
            .cancel("tenant-1", &test_attribution(), &task_id)
            .await
            .unwrap());
        let receipt = running.await.unwrap();
        assert_eq!(receipt.state, ExecutionState::Cancelled);
        assert!(matches!(
            tasks.specs.lock().unwrap()[0].input,
            TaskRequestView::Sensitive { .. }
        ));
        assert!(usage.writes.lock().unwrap().is_empty());
        assert!(!engine
            .cancel("tenant-1", &test_attribution(), &task_id)
            .await
            .unwrap());
        let events = llm_log_events("llm-log-test-cancel");
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].0, "aicc.llm.input");
        assert_eq!(events[1].0, "aicc.llm.error");
        assert_eq!(events[1].1["status"], "cancelled");
        assert_eq!(events[1].1["error"]["code"], "cancelled");
    }

    #[tokio::test]
    async fn transient_failure_retries_same_model_then_fails_over() {
        init_llm_test_logger();
        let providers = Arc::new(FakeProviders::default());
        providers.plans.lock().unwrap().extend([
            StartPlan::Failure(ProviderStartFailure::before_accept(
                ProtocolError::new(ProtocolErrorKind::Timeout, "echoed user content")
                    .with_request_id(Some("request-first".to_owned())),
                true,
            )),
            StartPlan::Failure(ProviderStartFailure::before_accept(
                ProtocolError::new(ProtocolErrorKind::Transport, "still unavailable"),
                true,
            )),
            StartPlan::Success(ProviderExecution::Immediate(output("fallback"))),
        ]);
        let (engine, _, _, _) = make_engine(providers.clone());
        let mut req = request(call("primary"));
        req.trace_id = Some("llm-log-test-failover".into());
        req.fallback = fallback_to(call("backup"));
        let receipt = engine.execute(req).await.unwrap();
        assert_eq!(receipt.state, ExecutionState::Succeeded);
        assert_eq!(
            providers.starts.lock().unwrap().as_slice(),
            ["model@primary", "model@primary", "model@backup"]
        );
        let events = llm_log_events("llm-log-test-failover");
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].0, "aicc.llm.input");
        assert_eq!(events[0].1["provider_instance_name"], "primary");
        assert_eq!(events[1].0, "aicc.llm.output");
        assert_eq!(events[1].1["provider_instance_name"], "backup");
        // The first failure, which the retry replaces, is named once.
        let retries = log_events("aicc.attempt.retry", "llm-log-test-failover");
        assert_eq!(retries.len(), 1);
        let retry = &retries[0].1;
        assert_eq!(retry["task_id"], receipt.task_id);
        assert_eq!(retry["attempt_id"], format!("{}:0:1", receipt.task_id));
        assert_eq!(retry["provider_instance_name"], "primary");
        assert_eq!(retry["error_kind"], "Timeout");
        assert_eq!(retry["request_id"], "request-first");
        assert!(retry["elapsed_ms"].is_u64());
        assert!(!retry.to_string().contains("echoed user content"));

        let providers = Arc::new(FakeProviders::default());
        providers.plans.lock().unwrap().extend([
            StartPlan::Failure(ProviderStartFailure::after_accept(ProtocolError::new(
                ProtocolErrorKind::Transport,
                "connection lost after submit",
            ))),
            StartPlan::Failure(ProviderStartFailure::after_accept(ProtocolError::new(
                ProtocolErrorKind::Transport,
                "connection still unavailable",
            ))),
            StartPlan::Success(ProviderExecution::Immediate(output("fallback"))),
        ]);
        let (engine, _, _, _) = make_engine(providers.clone());
        let mut req = request(call("primary"));
        req.idempotency_key = "idem-2".into();
        req.fallback = fallback_to(call("backup"));
        assert_eq!(
            engine.execute(req).await.unwrap().state,
            ExecutionState::Succeeded
        );
        assert_eq!(
            providers.starts.lock().unwrap().as_slice(),
            ["model@primary", "model@primary", "model@backup"]
        );
    }

    #[derive(Default)]
    struct FakeAdmission {
        deny: Mutex<Vec<String>>,
        admitted: Mutex<Vec<String>>,
        settled: Mutex<Vec<(String, AttemptSettlement)>>,
    }

    #[async_trait]
    impl AdmissionPort for FakeAdmission {
        async fn admit(
            &self,
            record: &ExecutionRecord,
            call: &ResolvedProviderCall,
            attempt_id: &str,
        ) -> Result<Option<crate::policy::ChargePlan>, AiccError> {
            if self.deny.lock().unwrap().contains(&call.exact_model) {
                return Err(AiccError::new(
                    AiccErrorCode::QuotaExhausted,
                    "a usage limit is used up",
                ));
            }
            self.admitted.lock().unwrap().push(attempt_id.to_string());
            Ok(Some(crate::policy::ChargePlan {
                attempt_id: attempt_id.to_string(),
                task_id: record.task_id.clone(),
                usage_event_id: record.usage_event_id.clone(),
                user_id: record.user_id.clone(),
                app_id: record.caller_app_id.clone(),
                operator_id: None,
                provider_instance_name: call.provider_instance_name.clone(),
                exact_model: call.exact_model.clone(),
                admitted_at_ms: 0,
                subjects: vec!["type:user".into()],
                price: crate::policy::PinnedCreditPrice {
                    kind: crate::policy::pricing::PinnedCreditKind::Free,
                    provider_coefficient: 0.0,
                    model_coefficient: 1.0,
                },
                counters: Vec::new(),
                token_metered: true,
            }))
        }

        async fn settle(
            &self,
            plan: &crate::policy::ChargePlan,
            settlement: AttemptSettlement,
        ) -> Option<SettledCharge> {
            let charged = matches!(settlement, AttemptSettlement::Usage(..))
                .then_some((1_500_000, buckyos_api::CreditChargeStatus::Charged));
            self.settled
                .lock()
                .unwrap()
                .push((plan.attempt_id.clone(), settlement));
            charged
        }
    }

    fn engine_with_admission(
        providers: Arc<FakeProviders>,
        admission: Arc<FakeAdmission>,
    ) -> ExecutionEngine {
        let (engine, _, _, _) = make_engine(providers);
        engine.with_admission(admission)
    }

    #[tokio::test]
    async fn each_attempt_is_reserved_before_start_and_settled_with_its_usage() {
        let providers = Arc::new(FakeProviders::default());
        providers.plans.lock().unwrap().extend([
            StartPlan::Failure(ProviderStartFailure::before_accept(
                ProtocolError::new(ProtocolErrorKind::Transport, "unavailable"),
                true,
            )),
            StartPlan::Success(ProviderExecution::Immediate(output("ok"))),
        ]);
        let admission = Arc::new(FakeAdmission::default());
        let engine = engine_with_admission(providers.clone(), admission.clone());
        let receipt = engine.execute(request(call("primary"))).await.unwrap();
        assert_eq!(receipt.state, ExecutionState::Succeeded);
        let task = receipt.task_id;
        assert_eq!(
            admission.admitted.lock().unwrap().as_slice(),
            [format!("{task}:0:1"), format!("{task}:0:2")]
        );
        let settled = admission.settled.lock().unwrap();
        assert_eq!(settled[0], (format!("{task}:0:1"), AttemptSettlement::Released));
        assert!(matches!(
            &settled[1],
            (id, AttemptSettlement::Usage(usage, ApiType::Llm, _)) if id == &format!("{task}:0:2") && usage.total_tokens == Some(3)
        ));
    }

    #[tokio::test]
    async fn the_usage_event_carries_the_credit_and_subjects_of_its_charge() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Immediate(output("ok"))));
        let admission = Arc::new(FakeAdmission::default());
        let (engine, _, _, usage) = make_engine(providers);
        let engine = engine.with_admission(admission);
        let receipt = engine.execute(request(call("primary"))).await.unwrap();
        assert_eq!(receipt.state, ExecutionState::Succeeded);
        let writes = usage.writes.lock().unwrap();
        let completion = writes.values().next().unwrap();
        assert_eq!(
            completion.credit,
            Some((1_500_000, buckyos_api::CreditChargeStatus::Charged))
        );
        assert_eq!(completion.subjects, ["type:user"]);
    }

    #[tokio::test]
    async fn quota_denial_fails_over_only_when_routing_allows_it() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Immediate(output("backup"))));
        let admission = Arc::new(FakeAdmission::default());
        admission.deny.lock().unwrap().push("model@primary".into());
        let engine = engine_with_admission(providers.clone(), admission.clone());
        let mut req = request(call("primary"));
        req.fallback = fallback_to(call("backup"));
        assert_eq!(
            engine.execute(req).await.unwrap().state,
            ExecutionState::Succeeded
        );
        assert_eq!(providers.starts.lock().unwrap().as_slice(), ["model@backup"]);

        let providers = Arc::new(FakeProviders::default());
        let engine = engine_with_admission(providers.clone(), admission);
        let mut req = request(call("primary"));
        req.idempotency_key = "idem-locked".into();
        let receipt = engine.execute(req).await.unwrap();
        assert_eq!(receipt.state, ExecutionState::Failed);
        assert_eq!(receipt.error.unwrap().code, AiccErrorCode::QuotaExhausted);
        assert!(providers.starts.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_accepted_video_job_is_never_retried_or_failed_over() {
        let providers = Arc::new(FakeProviders::default());
        providers.plans.lock().unwrap().extend([
            StartPlan::Failure(ProviderStartFailure::after_accept(ProtocolError::new(
                ProtocolErrorKind::Transport,
                "connection lost after submit",
            ))),
            StartPlan::Success(ProviderExecution::Immediate(output("duplicate"))),
        ]);
        let (engine, _, _, _) = make_engine(providers.clone());
        let mut primary = call("primary");
        primary.api_type = ApiType::VideoGenerate;
        let mut backup = call("backup");
        backup.api_type = ApiType::VideoGenerate;
        let mut req = request(primary);
        req.fallback = fallback_to(backup);
        let receipt = engine.execute(req).await.unwrap();
        assert_eq!(receipt.state, ExecutionState::Failed);
        assert_eq!(receipt.error.unwrap().code, AiccErrorCode::ProviderError);
        assert_eq!(
            providers.starts.lock().unwrap().as_slice(),
            ["model@primary"]
        );

        // A submit the Provider answered with an error status left no job, so
        // the usual failover still applies.
        let providers = Arc::new(FakeProviders::default());
        providers.plans.lock().unwrap().extend([
            StartPlan::Failure(ProviderStartFailure::native_submit_rejected(
                ProtocolError::new(ProtocolErrorKind::InvalidRequest, "model does not exist")
                    .with_provider_code(Some("1211".to_owned())),
            )),
            StartPlan::Success(ProviderExecution::Immediate(output("fallback"))),
        ]);
        let (engine, _, _, _) = make_engine(providers.clone());
        let mut primary = call("primary");
        primary.api_type = ApiType::VideoGenerate;
        let mut backup = call("backup");
        backup.api_type = ApiType::VideoGenerate;
        let mut req = request(primary);
        req.idempotency_key = "idem-video-rejected".into();
        req.fallback = fallback_to(backup);
        assert_eq!(
            engine.execute(req).await.unwrap().state,
            ExecutionState::Succeeded
        );
        assert_eq!(
            providers.starts.lock().unwrap().last().map(String::as_str),
            Some("model@backup")
        );
    }

    #[tokio::test]
    async fn accepted_failures_are_charged_as_unknown_usage() {
        let providers = Arc::new(FakeProviders::default());
        providers.plans.lock().unwrap().push_back(StartPlan::Failure(
            ProviderStartFailure::after_accept(ProtocolError::new(
                ProtocolErrorKind::InvalidRequest,
                "rejected after submit",
            )),
        ));
        let admission = Arc::new(FakeAdmission::default());
        let engine = engine_with_admission(providers, admission.clone());
        let receipt = engine.execute(request(call("primary"))).await.unwrap();
        assert_eq!(receipt.state, ExecutionState::Failed);
        assert_eq!(
            admission.settled.lock().unwrap()[0].1,
            AttemptSettlement::Unknown
        );
    }

    #[tokio::test]
    async fn unavailable_model_skips_same_model_retry_and_fails_over() {
        let providers = Arc::new(FakeProviders::default());
        providers.plans.lock().unwrap().extend([
            StartPlan::Failure(ProviderStartFailure::after_accept(
                ProtocolError::new(ProtocolErrorKind::InvalidRequest, "model does not exist")
                    .with_provider_code(Some("1211".to_owned())),
            )),
            StartPlan::Success(ProviderExecution::Immediate(output("fallback"))),
        ]);
        let (engine, _, _, _) = make_engine(providers.clone());
        let mut req = request(call("primary"));
        req.fallback = fallback_to(call("backup"));

        assert_eq!(
            engine.execute(req).await.unwrap().state,
            ExecutionState::Succeeded
        );
        assert_eq!(
            providers.starts.lock().unwrap().as_slice(),
            ["model@primary", "model@backup"]
        );
    }

    #[tokio::test]
    async fn a_long_retry_after_or_a_lasting_condition_skips_same_model_retry() {
        let cases = [
            ProtocolError::new(ProtocolErrorKind::Transport, "busy")
                .with_provider_code(Some("resource_busy".to_owned()))
                .with_http_status(503)
                .with_retry_after(Some(Duration::from_secs(60))),
            ProtocolError::new(ProtocolErrorKind::Transport, "does not fit")
                .with_provider_code(Some("insufficient_memory".to_owned()))
                .with_http_status(503),
            ProtocolError::new(ProtocolErrorKind::Transport, "still loading")
                .with_provider_code(Some("model_load_timeout".to_owned()))
                .with_http_status(503),
        ];
        for (index, error) in cases.into_iter().enumerate() {
            let providers = Arc::new(FakeProviders::default());
            providers.plans.lock().unwrap().extend([
                StartPlan::Failure(ProviderStartFailure::after_accept(error.clone())),
                StartPlan::Failure(ProviderStartFailure::after_accept(error.clone())),
                StartPlan::Success(ProviderExecution::Immediate(output("fallback"))),
            ]);
            let (engine, _, _, _) = make_engine(providers.clone());
            let mut req = request(call("primary"));
            req.idempotency_key = format!("idem-lasting-{index}");
            let receipt = engine.execute(req).await.unwrap();
            assert_eq!(receipt.state, ExecutionState::Failed, "{error:?}");
            assert_eq!(
                providers.starts.lock().unwrap().as_slice(),
                ["model@primary"],
                "{error:?}"
            );

            providers.starts.lock().unwrap().clear();
            let fallback = Arc::new(FixedFallback {
                call: Mutex::new(Some(call("backup"))),
                reasons: Mutex::new(Vec::new()),
            });
            let mut req = request(call("primary"));
            req.idempotency_key = format!("idem-lasting-fallback-{index}");
            req.fallback = Some(fallback.clone());
            assert_eq!(
                engine.execute(req).await.unwrap().state,
                ExecutionState::Succeeded,
                "{error:?}"
            );
            assert_eq!(
                providers.starts.lock().unwrap().as_slice(),
                ["model@primary", "model@backup"],
                "{error:?}"
            );
            assert_eq!(
                fallback.reasons.lock().unwrap().as_slice(),
                ["model@primary:provider_unavailable"]
            );
        }
    }

    #[tokio::test]
    async fn without_a_policy_a_failing_model_is_never_replaced() {
        // Two Providers could serve the request; with no unavailable policy
        // the second one receives nothing however often the first fails.
        let providers = Arc::new(FakeProviders::default());
        for _ in 0..20 {
            providers
                .plans
                .lock()
                .unwrap()
                .push_back(StartPlan::Failure(ProviderStartFailure::before_accept(
                    ProtocolError::new(ProtocolErrorKind::Transport, "503 upstream")
                        .with_http_status(503),
                    true,
                )));
        }
        let (engine, _, _, _) = make_engine(providers.clone());
        for attempt in 0..10 {
            let mut req = request(call("primary"));
            req.idempotency_key = format!("idem-no-policy-{attempt}");
            let receipt = engine.execute(req).await.unwrap();
            assert_eq!(receipt.state, ExecutionState::Failed);
        }
        let starts = providers.starts.lock().unwrap();
        assert!(starts.iter().all(|model| model == "model@primary"));
        assert_eq!(starts.len(), 20, "each request retries the same model once");
    }

    #[tokio::test]
    async fn a_provider_failure_names_the_instance_and_keeps_the_http_status() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Failure(ProviderStartFailure::before_accept(
                ProtocolError::new(
                    ProtocolErrorKind::Authentication,
                    "OpenAI HTTP 401 Unauthorized authentication_error: Invalid API Key",
                )
                .with_provider_code(Some("401".into()))
                .with_http_status(401),
                false,
            )));
        let (engine, _, _, _) = make_engine(providers);
        let receipt = engine.execute(request(call("local"))).await.unwrap();
        assert_eq!(receipt.state, ExecutionState::Failed);
        let error = receipt.error.unwrap();
        assert_eq!(
            error.message,
            "provider local: OpenAI HTTP 401 Unauthorized authentication_error: Invalid API Key"
        );
        let details = error.details.unwrap();
        assert_eq!(details["provider_instance_name"], "local");
        assert_eq!(details["http_status"], 401);
    }

    #[tokio::test]
    async fn a_policy_switches_once_and_reports_both_failures() {
        let providers = Arc::new(FakeProviders::default());
        for _ in 0..4 {
            providers
                .plans
                .lock()
                .unwrap()
                .push_back(StartPlan::Failure(ProviderStartFailure::before_accept(
                    ProtocolError::new(ProtocolErrorKind::Timeout, "timed out"),
                    true,
                )));
        }
        let (engine, _, _, _) = make_engine(providers.clone());
        let fallback = Arc::new(FixedFallback {
            call: Mutex::new(Some(call("backup"))),
            reasons: Mutex::new(Vec::new()),
        });
        let mut req = request(call("primary"));
        req.fallback = Some(fallback.clone());
        let receipt = engine.execute(req).await.unwrap();
        assert_eq!(receipt.state, ExecutionState::Failed);
        assert_eq!(
            providers.starts.lock().unwrap().as_slice(),
            ["model@primary", "model@primary", "model@backup", "model@backup"]
        );
        assert_eq!(
            fallback.reasons.lock().unwrap().as_slice(),
            ["model@primary:timeout"],
            "the policy is asked once per request"
        );
        let error = receipt.error.unwrap();
        assert!(error.message.contains("model@primary failed"), "{}", error.message);
        assert!(error.message.contains("fallback model@backup failed"), "{}", error.message);
        let details = error.details.unwrap();
        assert_eq!(details["fallback"]["from"]["exact_model"], "model@primary");
        assert_eq!(details["fallback"]["to"]["exact_model"], "model@backup");
    }

    #[tokio::test]
    async fn usage_of_a_switched_request_belongs_to_the_backup() {
        let providers = Arc::new(FakeProviders::default());
        let refused = || {
            StartPlan::Failure(ProviderStartFailure::before_accept(
                ProtocolError::new(ProtocolErrorKind::Transport, "connection refused"),
                true,
            ))
        };
        providers.plans.lock().unwrap().extend([
            refused(),
            refused(),
            StartPlan::Success(ProviderExecution::Immediate(ProtocolOutput {
                value: json!({"ok": true}),
                usage: Some(token_usage(3, 4)),
                artifacts: Vec::new(),
            })),
        ]);
        let (engine, _, _, usage) = make_engine(providers.clone());
        let mut req = request(call("primary"));
        req.fallback = fallback_to(call("backup"));
        assert_eq!(
            engine.execute(req).await.unwrap().state,
            ExecutionState::Succeeded
        );
        let writes = usage.writes.lock().unwrap();
        assert_eq!(writes.len(), 1);
        let completion = writes.values().next().unwrap();
        assert_eq!(completion.provider_instance_name, "backup");
        assert_eq!(completion.fallback_from.as_deref(), Some("model@primary"));
    }

    #[test]
    fn only_unavailability_lets_a_policy_switch_models() {
        let failure = |error: ProtocolError, retryable: bool| {
            ProviderStartFailure::before_accept(error, retryable)
        };
        let status = |kind, code: u16| ProtocolError::new(kind, "upstream").with_http_status(code);
        let cases = [
            (failure(status(ProtocolErrorKind::Transport, 503), true), Some("provider_unavailable")),
            (failure(status(ProtocolErrorKind::Transport, 429), true), Some("provider_unavailable")),
            (failure(ProtocolError::new(ProtocolErrorKind::Transport, "reset"), true), Some("provider_unavailable")),
            (failure(ProtocolError::new(ProtocolErrorKind::Timeout, "slow"), true), Some("timeout")),
            (
                failure(
                    ProtocolError::new(ProtocolErrorKind::InvalidRequest, "model not found")
                        .with_http_status(404),
                    true,
                ),
                Some("model_unavailable"),
            ),
            (failure(status(ProtocolErrorKind::ProviderRejected, 402), true), Some("upstream_quota_exhausted")),
            (
                failure(ProtocolError::new(ProtocolErrorKind::Transport, "insufficient balance"), true),
                Some("upstream_quota_exhausted"),
            ),
            (failure(status(ProtocolErrorKind::InvalidRequest, 400), false), None),
            (failure(status(ProtocolErrorKind::Authentication, 401), false), None),
            (failure(status(ProtocolErrorKind::Authentication, 403), false), None),
            (failure(status(ProtocolErrorKind::Transport, 409), true), None),
            (failure(ProtocolError::new(ProtocolErrorKind::Cancelled, "cancelled"), true), None),
            (
                failure(
                    ProtocolError::new(ProtocolErrorKind::Transport, "cut off")
                        .with_usage(Some(token_usage(1, 1))),
                    true,
                ),
                None,
            ),
            (
                ProviderStartFailure::native_submit_unknown(ProtocolError::new(
                    ProtocolErrorKind::Transport,
                    "no answer after submit",
                )),
                None,
            ),
        ];
        for (failure, expected) in cases {
            assert_eq!(unavailable_trigger(&failure), expected, "{:?}", failure.error);
        }
        let accepted_video = ProviderStartFailure::after_accept(ProtocolError::new(
            ProtocolErrorKind::Transport,
            "lost",
        ))
        .for_api(ApiType::VideoGenerate);
        assert_eq!(unavailable_trigger(&accepted_video), None);
    }

    #[tokio::test]
    async fn native_task_is_pinned_and_recovers_after_engine_restart() {
        let providers = Arc::new(FakeProviders::default());
        let mut handle = NativeTaskHandle::new("remote-1").unwrap();
        handle.state = NativeTaskState::Queued;
        handle.poll_after = Some(Duration::from_secs(2));
        handle.cancel_supported = true;
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                handle,
                resume: resume_descriptor(),
            }));
        providers.polls.lock().unwrap().extend([
            NativeTaskPoll::Pending(
                NativeTaskState::Running,
                Some(json!({"frames_generated": 2, "input": "private-marker"})),
                None,
            ),
            NativeTaskPoll::Complete(output("video")),
        ]);
        *providers.completion_cost.lock().unwrap() = Some(AiCost {
            amount: 1.5,
            currency: "EUR".into(),
        });
        let (engine, store, tasks, usage) = make_engine(providers.clone());
        let mut req = request(call("primary"));
        req.canonical_body["task_options"] = json!({"omit_input": true});
        let started = engine.execute(req).await.unwrap();
        assert_eq!(started.state, ExecutionState::Queued);
        assert_eq!(started.provider_task_ref.as_deref(), Some("remote-1"));
        assert_eq!(started.initial_poll_after, Some(Duration::from_secs(2)));
        let persisted = store.get_task(&started.task_id).await.unwrap().unwrap();
        assert_eq!(persisted.trace_id.as_deref(), Some("trace-1"));
        assert_eq!(persisted.user_id, "user-1");
        assert_eq!(persisted.request_model, "smart-chat");
        assert_eq!(persisted.usage_event_id, usage_event_id(&started.task_id));
        let binding = persisted.binding.as_ref().unwrap();
        assert_eq!(binding.runtime_generation, 7);
        assert_eq!(binding.resume.as_ref().unwrap(), &resume_descriptor());
        let encoded = serde_json::to_string(binding).unwrap();
        assert!(encoded.contains("system-config://secrets/aicc/fixed-provider"));
        assert!(!encoded.contains("plaintext-secret"));
        assert_eq!(providers.start_generations.lock().unwrap().as_slice(), [7]);

        let restarted = ExecutionEngine::new(store, tasks.clone(), providers, usage.clone());
        let recovered = restarted.recover().await.unwrap();
        assert_eq!(recovered[0].state, ExecutionState::Succeeded);
        let progress = serde_json::to_string(&*tasks.events.lock().unwrap()).unwrap();
        assert!(progress.contains("provider_progress"));
        assert!(!progress.contains("private-marker"));
        let writes = usage.writes.lock().unwrap();
        assert_eq!(writes.len(), 1);
        let completion = writes.values().next().unwrap();
        assert_eq!(completion.event_id, usage_event_id(&started.task_id));
        assert_eq!(completion.trace_id.as_deref(), Some("trace-1"));
        assert_eq!(completion.user_id, "user-1");
        assert_eq!(completion.request_model, "smart-chat");
        assert_eq!(completion.provider_instance_name, "primary");
        assert_eq!(completion.provider_model, "model@primary");
        assert_eq!(
            completion.finance_snapshot,
            Some(AiCost {
                amount: 1.5,
                currency: "EUR".into(),
            })
        );
        assert!(completion.completed_at_ms > 0);
        drop(writes);
        assert!(tasks.events.lock().unwrap().iter().all(|(_, _, data)| {
            data.pointer("/request/trace_id").and_then(Value::as_str) == Some("trace-1")
        }));
        assert_eq!(
            tasks.completed.lock().unwrap().as_slice(),
            [(started.task_id, Some("trace-1".into()))]
        );
    }

    #[tokio::test]
    async fn dropped_native_driver_resumes_without_resubmitting() {
        let providers = Arc::new(FakeProviders::default());
        let mut handle = NativeTaskHandle::new("remote-driver-drop").unwrap();
        handle.state = NativeTaskState::Queued;
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                handle,
                resume: resume_descriptor(),
            }));
        providers
            .polls
            .lock()
            .unwrap()
            .push_back(NativeTaskPoll::Complete(output("completed")));
        let (engine, store, tasks, usage) = make_engine(providers.clone());
        let started = engine.execute(request(call("primary"))).await.unwrap();
        let task_id = started.task_id.clone();
        let running = engine.clone();
        let driver = tokio::spawn(async move {
            running
                .drive_native_after(&task_id, Some(Duration::from_secs(60)))
                .await
        });
        tokio::time::timeout(Duration::from_secs(1), async {
            while !engine.active.lock().unwrap().contains_key(&started.task_id) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        driver.abort();
        assert!(driver.await.unwrap_err().is_cancelled());
        assert!(engine.active.lock().unwrap().is_empty());
        tokio::time::timeout(Duration::from_secs(3), async {
            while store
                .get_task(&started.task_id)
                .await
                .unwrap()
                .unwrap()
                .state
                != ExecutionState::Succeeded
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(providers.starts.lock().unwrap().len(), 1);
        assert_eq!(tasks.completed.lock().unwrap().len(), 1);
        assert_eq!(usage.writes.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn native_polling_can_recover_after_a_progress_storage_error() {
        let providers = Arc::new(FakeProviders::default());
        let mut handle = NativeTaskHandle::new("remote-storage-recovery").unwrap();
        handle.state = NativeTaskState::Queued;
        handle.poll_after = Some(Duration::ZERO);
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                handle,
                resume: resume_descriptor(),
            }));
        providers.polls.lock().unwrap().extend([
            NativeTaskPoll::Pending(NativeTaskState::Running, None, Some(Duration::ZERO)),
            NativeTaskPoll::Pending(NativeTaskState::Running, None, Some(Duration::ZERO)),
            NativeTaskPoll::Complete(output("completed")),
        ]);
        let (engine, store, tasks, usage) = make_engine(providers.clone());
        let started = engine.execute(request(call("primary"))).await.unwrap();
        *store.set_running_error.lock().unwrap() = Some(aicc_error(
            AiccErrorCode::InternalError,
            "database is locked",
            true,
        ));
        let error = engine.drive_native(&started.task_id).await.unwrap_err();
        assert_eq!(error.message, "database is locked");
        assert!(engine.active.lock().unwrap().is_empty());
        *store.set_running_error.lock().unwrap() = Some(aicc_error(
            AiccErrorCode::InternalError,
            "database is still locked",
            true,
        ));
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if store
                    .get_task(&started.task_id)
                    .await
                    .unwrap()
                    .unwrap()
                    .state
                    == ExecutionState::Succeeded
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(providers.starts.lock().unwrap().len(), 1);
        assert_eq!(usage.writes.lock().unwrap().len(), 1);
        assert_eq!(tasks.completed.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn native_polling_survives_transient_taskmgr_progress_failure_without_resubmitting() {
        for retriable in [true, false] {
            let providers = Arc::new(FakeProviders::default());
            let mut handle = NativeTaskHandle::new("remote-progress-recovery").unwrap();
            handle.state = NativeTaskState::Queued;
            handle.poll_after = Some(Duration::ZERO);
            providers
                .plans
                .lock()
                .unwrap()
                .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                    handle,
                    resume: resume_descriptor(),
                }));
            providers.polls.lock().unwrap().extend([
                NativeTaskPoll::Pending(NativeTaskState::Running, None, Some(Duration::ZERO)),
                NativeTaskPoll::Complete(output("completed")),
            ]);
            let (engine, store, tasks, usage) = make_engine(providers.clone());
            let started = engine.execute(request(call("primary"))).await.unwrap();
            *tasks.report_error.lock().unwrap() = Some(aicc_error(
                AiccErrorCode::InternalError,
                "TaskMgr progress unavailable",
                retriable,
            ));
            let completed = engine.drive_native(&started.task_id).await.unwrap();
            assert_eq!(
                completed.state,
                if retriable {
                    ExecutionState::Succeeded
                } else {
                    ExecutionState::Failed
                }
            );
            assert!(engine.active.lock().unwrap().is_empty());
            assert_eq!(providers.start_generations.lock().unwrap().len(), 1);
            assert_eq!(usage.writes.lock().unwrap().len(), usize::from(retriable));
            let persisted = store.get_task(&started.task_id).await.unwrap().unwrap();
            assert_eq!(
                persisted.binding.unwrap().remote_task_id.as_deref(),
                Some("remote-progress-recovery")
            );
            assert_eq!(
                tasks.completed.lock().unwrap().len(),
                usize::from(retriable)
            );
            assert_eq!(tasks.failed.lock().unwrap().len(), usize::from(!retriable));
        }
    }

    #[tokio::test]
    async fn native_result_registration_error_retries_same_remote_task() {
        let providers = Arc::new(FakeProviders::default());
        let handle = NativeTaskHandle::new("remote-artifact-retry").unwrap();
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                handle,
                resume: resume_descriptor(),
            }));
        for _ in 0..2 {
            providers.poll_errors.lock().unwrap().push_back(
                NativeTaskResumeError::ResultMaterialization(ProtocolError::new(
                    ProtocolErrorKind::Transport,
                    "inline artifact ownership write failed",
                )),
            );
        }
        providers
            .polls
            .lock()
            .unwrap()
            .push_back(NativeTaskPoll::Complete(output("saved")));
        let (engine, store, tasks, usage) = make_engine(providers.clone());
        let started = engine.execute(request(call("primary"))).await.unwrap();

        let completed = tokio::time::timeout(
            Duration::from_secs(2),
            engine.drive_native(&started.task_id),
        )
        .await
        .unwrap()
        .unwrap();

        assert_eq!(completed.state, ExecutionState::Succeeded);
        assert_eq!(providers.starts.lock().unwrap().len(), 1);
        assert_eq!(
            *providers.polled_ids.lock().unwrap(),
            vec![Some("remote-artifact-retry".into()); 3]
        );
        assert_eq!(tasks.completed.lock().unwrap().len(), 1);
        assert!(tasks.failed.lock().unwrap().is_empty());
        assert_eq!(usage.writes.lock().unwrap().len(), 1);
        assert_eq!(
            store
                .get_task(&started.task_id)
                .await
                .unwrap()
                .unwrap()
                .output
                .unwrap()
                .value["text"],
            "saved"
        );
    }

    #[tokio::test]
    async fn native_result_materialization_retries_respect_deadline() {
        let providers = Arc::new(FakeProviders::default());
        let handle = NativeTaskHandle::new("remote-retry-timeout").unwrap();
        let mut resume = resume_descriptor();
        resume.max_poll_duration_ms = 50;
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                handle,
                resume,
            }));
        *providers.poll_error.lock().unwrap() = Some(NativeTaskResumeError::ResultMaterialization(
            ProtocolError::new(
                ProtocolErrorKind::Transport,
                "temporary result storage failure",
            ),
        ));
        let (engine, _, tasks, usage) = make_engine(providers.clone());
        let started = engine.execute(request(call("primary"))).await.unwrap();

        let completed = tokio::time::timeout(
            Duration::from_secs(1),
            engine.drive_native(&started.task_id),
        )
        .await
        .unwrap()
        .unwrap();

        assert_eq!(completed.state, ExecutionState::Failed);
        assert_eq!(completed.error.unwrap().code, AiccErrorCode::Timeout);
        assert_eq!(providers.starts.lock().unwrap().len(), 1);
        assert_eq!(providers.polled_ids.lock().unwrap().len(), 1);
        assert_eq!(tasks.failed.lock().unwrap().len(), 1);
        assert!(usage.writes.lock().unwrap().is_empty());
        assert!(engine.active.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn native_ambiguous_fallback_transport_error_is_not_retried() {
        let providers = Arc::new(FakeProviders::default());
        let handle = NativeTaskHandle::new("remote-url").unwrap();
        let mut resume = resume_descriptor();
        resume.url_fallback = Some(NativeTaskUrlFallback {
            method: "image.img2img".into(),
            canonical_params: json!({"exact_model":"image@test"}),
            target: NativeTaskUrlFallbackTarget::Bytes,
        });
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                handle,
                resume,
            }));
        *providers.poll_error.lock().unwrap() =
            Some(NativeTaskResumeError::Protocol(ProtocolError::new(
                ProtocolErrorKind::Transport,
                "fallback submission response lost",
            )));
        let (engine, _, tasks, _) = make_engine(providers.clone());
        let started = engine.execute(request(call("primary"))).await.unwrap();

        let receipt = tokio::time::timeout(
            Duration::from_secs(1),
            engine.drive_native(&started.task_id),
        )
        .await
        .unwrap()
        .unwrap();

        assert_eq!(receipt.state, ExecutionState::Failed);
        assert_eq!(
            *providers.polled_ids.lock().unwrap(),
            vec![Some("remote-url".into())]
        );
        assert_eq!(tasks.failed.lock().unwrap().len(), 1);
        assert_eq!(providers.starts.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn native_rebound_storage_retries_respect_deadline() {
        for fail_terminal_write in [false, true] {
            let providers = Arc::new(FakeProviders::default());
            let first = NativeTaskHandle::new("remote-url").unwrap();
            let mut resume = resume_descriptor();
            resume.max_poll_duration_ms = 50;
            providers
                .plans
                .lock()
                .unwrap()
                .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                    handle: first,
                    resume: resume.clone(),
                }));
            let rebound = NativeTaskHandle::new("remote-bytes").unwrap();
            providers
                .polls
                .lock()
                .unwrap()
                .push_back(NativeTaskPoll::Rebound(rebound, resume));
            let (engine, store, tasks, _) = make_engine(providers.clone());
            let started = engine.execute(request(call("primary"))).await.unwrap();
            let storage_error =
                aicc_error(AiccErrorCode::InternalError, "database is locked", true);
            *store.persistent_running_error.lock().unwrap() = Some(storage_error.clone());
            if fail_terminal_write {
                *store.fail_error.lock().unwrap() = Some(storage_error);
            }

            let result = tokio::time::timeout(
                Duration::from_secs(1),
                engine.drive_native(&started.task_id),
            )
            .await
            .expect("rebound persistence must honor the polling deadline");
            assert_eq!(result.is_err(), fail_terminal_write);
            tokio::time::timeout(Duration::from_secs(1), async {
                while store
                    .get_task(&started.task_id)
                    .await
                    .unwrap()
                    .unwrap()
                    .state
                    != ExecutionState::Failed
                {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();

            let record = store.get_task(&started.task_id).await.unwrap().unwrap();
            assert_eq!(record.error.unwrap().code, AiccErrorCode::Timeout);
            assert_eq!(providers.starts.lock().unwrap().len(), 1);
            assert_eq!(
                *providers.polled_ids.lock().unwrap(),
                vec![Some("remote-url".into())]
            );
            assert_eq!(tasks.failed.lock().unwrap().len(), 1);
            assert!(providers
                .released_inputs
                .lock()
                .unwrap()
                .contains(&(Some("remote-bytes".into()), true)));
            assert!(engine.active.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn native_rebound_storage_retries_stop_when_cancelled() {
        let providers = Arc::new(FakeProviders::default());
        let mut first = NativeTaskHandle::new("remote-url").unwrap();
        first.cancel_supported = true;
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                handle: first,
                resume: resume_descriptor(),
            }));
        let mut rebound = NativeTaskHandle::new("remote-bytes").unwrap();
        rebound.cancel_supported = true;
        providers
            .polls
            .lock()
            .unwrap()
            .push_back(NativeTaskPoll::Rebound(rebound, resume_descriptor()));
        *providers.cancel_result.lock().unwrap() = true;
        let (engine, store, tasks, _) = make_engine(providers.clone());
        let started = engine.execute(request(call("primary"))).await.unwrap();
        *store.persistent_running_error.lock().unwrap() = Some(aicc_error(
            AiccErrorCode::InternalError,
            "database is locked",
            true,
        ));
        let running = engine.clone();
        let task_id = started.task_id.clone();
        let driver = tokio::spawn(async move { running.drive_native(&task_id).await });
        tokio::time::timeout(Duration::from_secs(1), async {
            while providers.polled_ids.lock().unwrap().is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(engine
            .cancel("tenant-1", &test_attribution(), &started.task_id)
            .await
            .unwrap());

        let receipt = tokio::time::timeout(Duration::from_secs(1), driver)
            .await
            .unwrap()
            .unwrap()
            .unwrap();

        assert_eq!(receipt.state, ExecutionState::Cancelled);
        assert!(providers
            .cancelled_ids
            .lock()
            .unwrap()
            .contains(&Some("remote-bytes".into())));
        assert!(providers
            .released_inputs
            .lock()
            .unwrap()
            .contains(&(Some("remote-bytes".into()), true)));
        assert_eq!(tasks.cancelled.lock().unwrap().len(), 1);
        assert!(tasks.failed.lock().unwrap().is_empty());
        assert_eq!(providers.starts.lock().unwrap().len(), 1);
        assert!(engine.active.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn native_url_fallback_rebinds_remote_id_without_changing_local_task() {
        let providers = Arc::new(FakeProviders::default());
        let mut first = NativeTaskHandle::new("remote-url").unwrap();
        first.state = NativeTaskState::Queued;
        first.poll_after = Some(Duration::ZERO);
        let mut first_resume = resume_descriptor();
        first_resume.url_fallback = Some(NativeTaskUrlFallback {
            method: "image.img2img".into(),
            canonical_params: json!({"exact_model":"image@test"}),
            target: NativeTaskUrlFallbackTarget::Bytes,
        });
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                handle: first,
                resume: first_resume,
            }));
        let mut rebound = NativeTaskHandle::new("remote-bytes").unwrap();
        rebound.state = NativeTaskState::Queued;
        rebound.poll_after = Some(Duration::ZERO);
        providers.polls.lock().unwrap().extend([
            NativeTaskPoll::Rebound(rebound, resume_descriptor()),
            NativeTaskPoll::Complete(output("image")),
        ]);
        let (engine, store, tasks, _) = make_engine(providers);
        let started = engine.execute(request(call("primary"))).await.unwrap();
        let local_task_id = started.task_id.clone();
        *store.set_running_error.lock().unwrap() = Some(aicc_error(
            AiccErrorCode::InternalError, "database is locked after rebound", true,
        ));

        let recovered = engine.recover().await.unwrap();

        assert_eq!(recovered[0].task_id, local_task_id);
        assert_eq!(recovered[0].state, ExecutionState::Succeeded);
        let persisted = store.get_task(&local_task_id).await.unwrap().unwrap();
        assert_eq!(
            persisted
                .binding
                .as_ref()
                .and_then(|binding| binding.remote_task_id.as_deref()),
            Some("remote-bytes")
        );
        assert!(tasks.events.lock().unwrap().iter().any(|(_, _, value)| {
            value.pointer("/progress/status").and_then(Value::as_str)
                == Some("provider_task_rebound_after_url_fallback")
        }));
    }

    #[tokio::test]
    async fn native_task_honors_submit_poll_after_before_first_poll() {
        let providers = Arc::new(FakeProviders::default());
        let mut handle = NativeTaskHandle::new("remote-delayed").unwrap();
        handle.state = NativeTaskState::Queued;
        handle.poll_after = Some(Duration::from_millis(100));
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                handle,
                resume: resume_descriptor(),
            }));
        providers
            .polls
            .lock()
            .unwrap()
            .push_back(NativeTaskPoll::Complete(output("video")));
        let (engine, _, _, _) = make_engine(providers.clone());
        let started = engine.execute(request(call("primary"))).await.unwrap();
        let initial_poll_after = started.initial_poll_after;
        let task_id = started.task_id;
        let engine = Arc::new(engine);
        let drive = {
            let engine = Arc::clone(&engine);
            tokio::spawn(async move {
                engine
                    .drive_native_after(&task_id, initial_poll_after)
                    .await
            })
        };

        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(providers.polls.lock().unwrap().len(), 1);

        let completed = tokio::time::timeout(Duration::from_secs(1), drive)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(completed.state, ExecutionState::Succeeded);
        assert!(providers.polls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn native_recovery_uses_original_pricing_after_catalog_price_changes() {
        let providers = Arc::new(FakeProviders::default());
        let mut handle = NativeTaskHandle::new("remote-priced").unwrap();
        handle.state = NativeTaskState::Queued;
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                handle,
                resume: resume_descriptor(),
            }));
        providers
            .polls
            .lock()
            .unwrap()
            .push_back(NativeTaskPoll::Complete(output("priced-native")));
        let original_call = token_priced_call("primary", 0.1, 0.2);
        let (engine, store, tasks, usage) = make_engine(providers.clone());
        let started = engine.execute(request(original_call)).await.unwrap();
        let pinned = store
            .get_task(&started.task_id)
            .await
            .unwrap()
            .unwrap()
            .binding
            .unwrap()
            .pricing
            .unwrap();
        let updated_call = token_priced_call("primary", 10.0, 20.0);
        assert_ne!(
            pinned,
            PinnedPricingSnapshot::from_call(&updated_call)
                .unwrap()
                .unwrap()
        );

        let restarted = ExecutionEngine::new(store, tasks, providers, usage.clone());
        restarted.recover().await.unwrap();
        assert_eq!(
            usage
                .writes
                .lock()
                .unwrap()
                .values()
                .next()
                .unwrap()
                .finance_snapshot,
            Some(AiCost {
                amount: 0.4,
                currency: "USD".into(),
            })
        );
    }

    #[tokio::test]
    async fn recovery_fails_terminally_when_pinned_credential_cannot_be_resolved() {
        let providers = Arc::new(FakeProviders::default());
        let mut handle = NativeTaskHandle::new("remote-credential-lost").unwrap();
        handle.state = NativeTaskState::Queued;
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                handle,
                resume: resume_descriptor(),
            }));
        let (engine, store, tasks, usage) = make_engine(providers.clone());
        let started = engine.execute(request(call("primary"))).await.unwrap();
        *providers.poll_error.lock().unwrap() = Some(NativeTaskResumeError::CredentialUnresolved);

        let restarted = ExecutionEngine::new(store.clone(), tasks.clone(), providers.clone(), usage);
        let recovered = restarted.recover().await.unwrap();
        assert_eq!(recovered[0].state, ExecutionState::Failed);
        assert!(providers.released_inputs.lock().unwrap().contains(&(Some("remote-credential-lost".into()), true)));
        let error = recovered[0].error.as_ref().unwrap();
        assert_eq!(error.code, AiccErrorCode::ProviderError);
        assert!(!error.retriable);
        assert_eq!(
            tasks.failed.lock().unwrap().as_slice(),
            [(started.task_id.clone(), Some("trace-1".into()))]
        );
        assert_eq!(
            store
                .get_task(&started.task_id)
                .await
                .unwrap()
                .unwrap()
                .state,
            ExecutionState::Failed
        );
    }

    #[tokio::test]
    async fn recovery_fails_orphan_submitted_task_and_still_resumes_healthy_tasks() {
        let providers = Arc::new(FakeProviders::default());
        let mut handle = NativeTaskHandle::new("remote-orphan-neighbor").unwrap();
        handle.state = NativeTaskState::Queued;
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                handle,
                resume: resume_descriptor(),
            }));
        let (engine, store, tasks, usage) = make_engine(providers.clone());

        let orphan_request = request(call("primary"));
        let orphan_scope = IdempotencyScope::new(
            orphan_request.tenant_id.clone(),
            orphan_request.primary.method.clone(),
            "orphan-1",
        )
        .unwrap();
        let orphan = ExecutionRecord {
            scope: orphan_scope,
            usage_event_id: "usage-orphan".into(),
            trace_id: orphan_request.trace_id.clone(),
            user_id: orphan_request.user_id.clone(),
            caller_app_id: orphan_request.caller_app_id.clone(),
            attribution: None,
            principal: None,
            request_model: orphan_request.request_model.clone(),
            body_fingerprint: canonical_body_fingerprint(&orphan_request.canonical_body).unwrap(),
            omit_task_input: false,
            task_id: "orphan-task".into(),
            event_ref: "orphan-task/events".into(),
            state: ExecutionState::Submitted,
            binding: None,
            output: None,
            error: None,
            created_at_ms: 1_000,
            expires_at_ms: 2_000,
        };
        store.claim(orphan).await.unwrap();

        let started = engine.execute(request(call("primary"))).await.unwrap();
        assert!(!started.state.is_terminal());
        *providers.poll_error.lock().unwrap() = Some(NativeTaskResumeError::ProviderInstanceMissing);

        let restarted = ExecutionEngine::new(store.clone(), tasks.clone(), providers, usage);
        let recovered = restarted.recover().await.unwrap();
        assert_eq!(recovered.len(), 2);

        let orphan_receipt = recovered
            .iter()
            .find(|receipt| receipt.task_id == "orphan-task")
            .expect("orphan task receipt");
        assert_eq!(orphan_receipt.state, ExecutionState::Failed);
        let orphan_error = orphan_receipt.error.as_ref().unwrap();
        assert_eq!(orphan_error.code, AiccErrorCode::InternalError);
        assert!(!orphan_error.retriable);
        assert_eq!(
            store.get_task("orphan-task").await.unwrap().unwrap().state,
            ExecutionState::Failed
        );

        let neighbor_receipt = recovered
            .iter()
            .find(|receipt| receipt.task_id == started.task_id)
            .expect("healthy task receipt");
        assert_eq!(neighbor_receipt.state, ExecutionState::Failed);
        assert_eq!(
            neighbor_receipt.error.as_ref().unwrap().code,
            AiccErrorCode::ProviderError
        );
        let failed_tasks: BTreeSet<String> = tasks
            .failed
            .lock()
            .unwrap()
            .iter()
            .map(|(task_id, _)| task_id.clone())
            .collect();
        assert_eq!(
            failed_tasks,
            BTreeSet::from(["orphan-task".to_string(), started.task_id.clone()])
        );
    }

    #[tokio::test]
    async fn cancel_fails_task_when_pinned_credential_changed() {
        let providers = Arc::new(FakeProviders::default());
        let mut handle = NativeTaskHandle::new("remote-cancel-credential-lost").unwrap();
        handle.state = NativeTaskState::Running;
        handle.cancel_supported = true;
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                handle,
                resume: resume_descriptor(),
            }));
        let (engine, store, tasks, _) = make_engine(providers.clone());
        let started = engine.execute(request(call("primary"))).await.unwrap();
        *providers.cancel_error.lock().unwrap() =
            Some(NativeTaskResumeError::CredentialChanged);

        let error = engine
            .cancel("tenant-1", &test_attribution(), &started.task_id)
            .await
            .unwrap_err();
        assert_eq!(error.code, AiccErrorCode::ProviderError);
        assert!(!error.retriable);
        assert_eq!(
            tasks.failed.lock().unwrap().as_slice(),
            [(started.task_id.clone(), Some("trace-1".into()))]
        );
        assert_eq!(
            store
                .get_task(&started.task_id)
                .await
                .unwrap()
                .unwrap()
                .state,
            ExecutionState::Failed
        );
    }

    #[tokio::test]
    async fn only_an_upstream_cancelled_status_confirms_the_provider_stopped() {
        let providers = Arc::new(FakeProviders::default());
        let mut handle = NativeTaskHandle::new("remote-stopped").unwrap();
        handle.state = NativeTaskState::Running;
        handle.cancel_supported = true;
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                handle,
                resume: resume_descriptor(),
            }));
        providers
            .polls
            .lock()
            .unwrap()
            .push_back(NativeTaskPoll::Failed(ProtocolError::new(
                ProtocolErrorKind::Cancelled,
                "provider stopped",
            )));
        let (engine, _, _, _) = make_engine(providers);
        let owner = test_attribution();
        let req = request(call("primary"));
        let method = req.primary.method.clone();
        let lookup = || engine.lookup("tenant-1", &owner, &method, "idem-1");
        let task = engine.execute(req).await.unwrap();
        assert_eq!(
            lookup().await.unwrap().upstream_cancel,
            UpstreamCancelStatus::Available
        );
        engine.drive_native(&task.task_id).await.unwrap();
        let ended = lookup().await.unwrap();
        assert_eq!(ended.state, InferenceState::Cancelled);
        assert_eq!(ended.upstream_cancel, UpstreamCancelStatus::Stopped);
        assert_eq!(ended.usage_status, InferenceUsageStatus::Unknown);
    }

    #[tokio::test]
    async fn unsupported_native_cancel_returns_error_and_keeps_polling() {
        let providers = Arc::new(FakeProviders::default());
        let mut handle = NativeTaskHandle::new("remote-no-cancel").unwrap();
        handle.state = NativeTaskState::Running;
        handle.poll_after = Some(Duration::from_secs(60));
        handle.cancel_supported = false;
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                handle,
                resume: resume_descriptor(),
            }));
        let (engine, store, tasks, usage) = make_engine(providers.clone());
        let started = engine.execute(request(call("primary"))).await.unwrap();

        let error = engine
            .cancel("tenant-1", &test_attribution(), &started.task_id)
            .await
            .unwrap_err();
        assert_eq!(error.code, AiccErrorCode::UnsupportedOperation);
        assert_eq!(
            store
                .get_task(&started.task_id)
                .await
                .unwrap()
                .unwrap()
                .state,
            ExecutionState::Running
        );
        assert!(tasks.cancelled.lock().unwrap().is_empty());
        assert!(usage.writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn cancel_is_tenant_scoped_and_blocks_late_completion() {
        let providers = Arc::new(FakeProviders::default());
        let mut handle = NativeTaskHandle::new("remote-1").unwrap();
        handle.state = NativeTaskState::Running;
        handle.cancel_supported = true;
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                handle,
                resume: resume_descriptor(),
            }));
        *providers.cancel_result.lock().unwrap() = true;
        let (engine, store, tasks, usage) = make_engine(providers);
        let receipt = engine.execute(request(call("primary"))).await.unwrap();
        let denied = engine
            .cancel("tenant-2", &test_attribution(), &receipt.task_id)
            .await
            .unwrap_err();
        assert_eq!(denied.code, AiccErrorCode::PolicyDenied);
        assert!(engine
            .cancel("tenant-1", &test_attribution(), &receipt.task_id)
            .await
            .unwrap());
        assert!(!engine
            .cancel("tenant-1", &test_attribution(), &receipt.task_id)
            .await
            .unwrap());
        let creator = tasks.specs.lock().unwrap()[0].creator.clone();
        assert_eq!(
            creator.auth_target().unwrap().canonical_key(),
            test_attribution().caller
        );
        assert_eq!(
            tasks.cancelled.lock().unwrap().as_slice(),
            [(receipt.task_id.clone(), Some("trace-1".into()), creator)]
        );

        let late = ExecutionOutput::try_from(output("late")).unwrap();
        assert!(!store.try_complete(&receipt.task_id, late).await.unwrap());
        assert!(usage.writes.lock().unwrap().is_empty());
        assert_eq!(
            store
                .get_task(&receipt.task_id)
                .await
                .unwrap()
                .unwrap()
                .state,
            ExecutionState::Cancelled
        );
    }

    #[tokio::test]
    async fn native_task_without_upstream_cancel_returns_unsupported_and_keeps_running() {
        let providers = Arc::new(FakeProviders::default());
        let mut handle = NativeTaskHandle::new("remote-1").unwrap();
        handle.state = NativeTaskState::Running;
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::NativeTask {
                handle,
                resume: resume_descriptor(),
            }));
        let (engine, store, tasks, _) = make_engine(providers);
        let receipt = engine.execute(request(call("primary"))).await.unwrap();
        assert_eq!(
            engine
                .cancel("tenant-1", &test_attribution(), &receipt.task_id)
                .await
                .unwrap_err()
                .code,
            AiccErrorCode::UnsupportedOperation
        );
        assert_eq!(
            store
                .get_task(&receipt.task_id)
                .await
                .unwrap()
                .unwrap()
                .state,
            ExecutionState::Running
        );
        assert!(tasks.cancelled.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn missing_usage_keeps_success_and_reports_unknown_usage() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Immediate(
                ProtocolOutput::new(json!({"text": "ok"})),
            )));
        let (engine, _, tasks, usage) = make_engine(providers);
        let receipt = engine.execute(request(call("primary"))).await.unwrap();
        assert_eq!(receipt.state, ExecutionState::Succeeded);
        assert!(receipt.error.is_none());
        let status = engine
            .lookup(
                "tenant-1",
                &test_attribution(),
                buckyos_api::ai_methods::CHAT_COMPLETIONS_CREATE,
                "idem-1",
            )
            .await
            .unwrap();
        assert_eq!(status.usage_status, InferenceUsageStatus::Unknown);
        assert!(status.usage.is_none());
        let writes = usage.writes.lock().unwrap();
        assert_eq!(writes.len(), 1);
        let recorded = writes.values().next().unwrap();
        assert!(recorded.usage.input_tokens.is_none());
        assert!(recorded.usage.output_tokens.is_none());
        assert!(recorded.usage.total_tokens.is_none());
        assert!(tasks.failed.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn invalid_final_cost_turns_success_into_provider_failure() {
        let providers = Arc::new(FakeProviders::default());
        providers
            .plans
            .lock()
            .unwrap()
            .push_back(StartPlan::Success(ProviderExecution::Immediate(output(
                "invalid-cost",
            ))));
        *providers.completion_cost.lock().unwrap() = Some(AiCost {
            amount: -0.01,
            currency: "USD".into(),
        });
        let (engine, _, tasks, usage) = make_engine(providers);
        let receipt = engine.execute(request(call("primary"))).await.unwrap();
        assert_eq!(receipt.state, ExecutionState::Failed);
        assert_eq!(receipt.error.unwrap().code, AiccErrorCode::ProviderError);
        assert!(usage.writes.lock().unwrap().is_empty());
        assert_eq!(
            tasks.failed.lock().unwrap().as_slice(),
            [("task-1".into(), Some("trace-1".into()))]
        );
    }
}

#[cfg(test)]
mod billing_boundary_tests;
