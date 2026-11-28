use super::*;
use crate::canonical::CanonicalFieldMapping;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum CatalogKind {
    ModelDriver,
    ProviderRules,
    KnownProvider,
}

impl fmt::Display for CatalogKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::ModelDriver => "model_driver",
            Self::ProviderRules => "provider_rules",
            Self::KnownProvider => "known_provider",
        })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct CurrentCatalogFile {
    pub kind: CatalogKind,
    pub contents: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CatalogDocuments {
    pub model_drivers: Vec<ModelDriverCatalog>,
    pub provider_rules: Vec<ProviderRulesCatalog>,
    pub known_providers: Vec<KnownProviderCatalog>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CatalogBuildOptions {
    pub supported_features: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelDriverCatalog {
    pub format: String,
    pub schema_version: u32,
    pub schema_revision: u32,
    pub model_driver_id: String,
    pub revision_seq: u64,
    #[serde(default)]
    pub required_features: Vec<String>,
    #[serde(default)]
    pub models: Vec<ModelExactRule>,
    #[serde(default)]
    pub patterns: Vec<ModelPatternRule>,
    #[serde(default)]
    pub defaults: ModelSemantics,
    #[serde(default)]
    pub specs: Vec<ModelSpec>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelSemantics {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_deployable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_driver: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameter_scale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_types: Option<BTreeSet<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logical_mounts: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<BTreeMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_fields: Option<BTreeMap<String, CanonicalFieldMapping>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_latency_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm: Option<LlmSemantics>,
}

impl ModelSemantics {
    pub(super) fn overlay(&self, rule: &Self) -> Self {
        Self {
            local_deployable: rule.local_deployable.or(self.local_deployable),
            model_driver: rule
                .model_driver
                .clone()
                .or_else(|| self.model_driver.clone()),
            exclude: rule.exclude.or(self.exclude),
            parameter_scale: rule
                .parameter_scale
                .clone()
                .or_else(|| self.parameter_scale.clone()),
            api_types: rule.api_types.clone().or_else(|| self.api_types.clone()),
            logical_mounts: rule
                .logical_mounts
                .clone()
                .or_else(|| self.logical_mounts.clone()),
            capabilities: rule
                .capabilities
                .clone()
                .or_else(|| self.capabilities.clone()),
            canonical_fields: rule
                .canonical_fields
                .clone()
                .or_else(|| self.canonical_fields.clone()),
            estimated_latency_ms: rule.estimated_latency_ms.or(self.estimated_latency_ms),
            quality_score: rule.quality_score.or(self.quality_score),
            latency_class: rule
                .latency_class
                .clone()
                .or_else(|| self.latency_class.clone()),
            cost_class: rule.cost_class.clone().or_else(|| self.cost_class.clone()),
            llm: rule.llm.clone().or_else(|| self.llm.clone()),
        }
    }
}

macro_rules! define_model_rule {
    ($name:ident, { $($identity:tt)* }) => {
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub(crate) struct $name {
            $($identity)*
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub local_deployable: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub model_driver: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub exclude: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub parameter_scale: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub api_types: Option<BTreeSet<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub logical_mounts: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub capabilities: Option<BTreeMap<String, Value>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub canonical_fields: Option<BTreeMap<String, CanonicalFieldMapping>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub estimated_latency_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub quality_score: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub latency_class: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub cost_class: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub llm: Option<LlmSemantics>,
        }
    };
}

define_model_rule!(ModelExactRule, { pub id: String, });
define_model_rule!(
    ModelPatternRule,
    {
        #[serde(rename = "match")]
        pub match_rule: MatchRule,
    }
);

macro_rules! model_rule_semantics {
    ($rule:expr) => {
        ModelSemantics {
            local_deployable: $rule.local_deployable,
            model_driver: $rule.model_driver.clone(),
            exclude: $rule.exclude,
            parameter_scale: $rule.parameter_scale.clone(),
            api_types: $rule.api_types.clone(),
            logical_mounts: $rule.logical_mounts.clone(),
            capabilities: $rule.capabilities.clone(),
            canonical_fields: $rule.canonical_fields.clone(),
            estimated_latency_ms: $rule.estimated_latency_ms,
            quality_score: $rule.quality_score,
            latency_class: $rule.latency_class.clone(),
            cost_class: $rule.cost_class.clone(),
            llm: $rule.llm.clone(),
        }
    };
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelSpec {
    pub id: String,
    #[serde(default)]
    pub direct_only: bool,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Effort {
    Native,
    None,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
    Thinking,
}

impl Effort {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::None => "none",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
            Self::Thinking => "thinking",
        }
    }

    pub(crate) fn variant(self) -> Option<String> {
        (self != Self::Native).then(|| format!("reasoning-{}", self.as_str()))
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ModelStability {
    Stable,
    Experimental,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LlmSemantics {
    pub spec: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_specs: Vec<LlmSpecBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family_id: Option<String>,
    pub effort: Effort,
    pub default_effort: Effort,
    pub supported_efforts: Vec<Effort>,
    pub stability: ModelStability,
    pub weight: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LlmSpecBinding {
    pub spec: String,
    pub effort: Effort,
    pub weight: f64,
}

impl LlmSemantics {
    pub(crate) fn spec_bindings(&self) -> impl Iterator<Item = (&str, Effort, f64)> {
        std::iter::once((self.spec.as_str(), self.effort, self.weight)).chain(
            self.additional_specs
                .iter()
                .map(|binding| (binding.spec.as_str(), binding.effort, binding.weight)),
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LlmModel {
    pub model_driver_id: String,
    pub origin_model_id: String,
    pub family: String,
    pub semantics: LlmSemantics,
}

pub(crate) fn family_segment(id: &str) -> String {
    id.split(['.', '/', '_', '-'])
        .filter(|part| !part.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join("-")
}

/// A standalone price entry.
///
/// Prices live outside `models`/`patterns` on purpose: nearly every model has
/// its own price, so carrying prices inside the technical rules meant an exact
/// rule per model, and an exact rule shadows every wildcard `patterns` entry.
/// Keeping prices here lets `models`/`patterns` stay grouped by model traits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelPricingRule {
    /// Exact model id. Mutually exclusive with `match`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Wildcard selector, evaluated only when no exact `id` matches.
    #[serde(default, rename = "match", skip_serializing_if = "Option::is_none")]
    pub match_rule: Option<MatchRule>,
    pub pricing: Pricing,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pricing {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ratio_exception: Option<String>,
    pub currency: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_1h_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_output_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_output_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_cost: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<PricingUnit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<f64>,
    #[serde(default)]
    pub rules: Vec<PricingRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tiers: Option<PricingTiers>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub time_windows: Vec<PricingTimeWindow>,
    /// Further unit prices added to `amount`, such as a per-reference-image
    /// charge on top of a per-second video price.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addons: Vec<PricingAddon>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PricingAddon {
    pub unit: PricingUnit,
    pub amount: f64,
}

impl Pricing {
    pub(crate) fn has_token_rates(&self) -> bool {
        [
            self.input_token,
            self.output_token,
            self.cache_input_token,
            self.cache_write_input_token,
            self.cache_write_1h_input_token,
            self.audio_input_token,
            self.image_input_token,
            self.audio_output_token,
            self.image_output_token,
        ]
        .into_iter()
        .chain(
            self.tiers
                .iter()
                .flat_map(|tiers| &tiers.steps)
                .flat_map(|step| {
                    [
                        step.input_token,
                        step.output_token,
                        step.cache_input_token,
                        step.cache_write_input_token,
                        step.cache_write_1h_input_token,
                        step.audio_input_token,
                        step.image_input_token,
                        step.audio_output_token,
                        step.image_output_token,
                    ]
                }),
        )
        .any(|rate| rate.is_some())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PricingUnit {
    Request,
    Image,
    AudioSecond,
    VideoSecond,
    Character,
    Second,
    Megapixel,
    /// Reference images submitted with a video request.
    ReferenceImage,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PricingRule {
    pub when: MatchRule,
    pub amount: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<PricingUnit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_1h_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_output_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_output_token: Option<f64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TierDimension {
    InputTokens,
    OutputTokens,
    TotalTokens,
    ContextTokens,
    RequestUnits,
    Characters,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TierMode {
    Volume,
    Graduated,
}

impl Default for TierMode {
    fn default() -> Self {
        TierMode::Volume
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PricingTierStep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up_to: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_1h_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_output_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_output_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<PricingUnit>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PricingTiers {
    pub dimension: TierDimension,
    #[serde(default)]
    pub mode: TierMode,
    pub steps: Vec<PricingTierStep>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PricingWeekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl PricingWeekday {
    /// 0 = Monday .. 6 = Sunday, matching the ordering used by [`day_index_from_epoch`].
    pub(crate) fn index(self) -> u8 {
        match self {
            Self::Mon => 0,
            Self::Tue => 1,
            Self::Wed => 2,
            Self::Thu => 3,
            Self::Fri => 4,
            Self::Sat => 5,
            Self::Sun => 6,
        }
    }
}

/// A wall-clock window during which a different set of rates applies (peak / off-peak
/// billing). `from`/`to` are `HH:MM` in the local clock implied by `utc_offset_minutes`;
/// `from > to` means the window wraps past midnight. Only the fields that are `Some`
/// override the base pricing, so a provider lists just what changes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PricingTimeWindow {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub utc_offset_minutes: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Vec<PricingWeekday>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_1h_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_input_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_output_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_output_token: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<PricingUnit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProviderRulesCatalog {
    pub format: String,
    pub schema_version: u32,
    pub schema_revision: u32,
    pub revision_seq: u64,
    pub provider_profile_id: String,
    #[serde(default)]
    pub reported_cost: Option<ReportedCostPolicy>,
    #[serde(default)]
    pub custom_provider_adapters: Vec<String>,
    /// Variants are the ones the channel's discovery lists and carry no
    /// provider options: the channel resolves them itself (another AICC).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub discovered_variants: bool,
    #[serde(default)]
    pub static_inventory_models: Vec<String>,
    #[serde(default)]
    pub model_driver_overrides: BTreeMap<String, String>,
    /// When present, model IDs written `<vendor>/<model>` are matched in the
    /// Model Driver this map names for the vendor, or in the Model Driver
    /// whose ID is the vendor itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_driver_vendor_prefixes: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub server_default_routes: BTreeMap<String, BTreeSet<String>>,
    #[serde(default)]
    pub supplemental_inventory_api_types: BTreeSet<String>,
    #[serde(default)]
    pub models: Vec<ProviderExactRule>,
    #[serde(default)]
    pub patterns: Vec<ProviderPatternRule>,
    /// Region/account-policy rules are independent from protocol mappings so a
    /// regional decision cannot accidentally shadow an operation rule.
    #[serde(default)]
    pub access_rules: Vec<ProviderAccessRule>,
    /// Prices, listed separately from the technical rules above.
    #[serde(default)]
    pub model_pricing: Vec<ModelPricingRule>,
    #[serde(default)]
    pub variants: Vec<ProviderVariantRule>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_variants: BTreeMap<String, Vec<ProviderVariantRule>>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProviderModelAccess {
    Allowed,
    Denied,
    #[default]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProviderAccessRule {
    #[serde(rename = "match")]
    pub match_rule: MatchRule,
    pub access: ProviderModelAccess,
}

macro_rules! define_provider_rule {
    ($name:ident, { $($identity:tt)* }) => {
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub(crate) struct $name {
            $($identity)*
        #[serde(default)]
        pub exclude: bool,
        /// The protocol client this model's bare `operations` and unmapped
        /// API types resolve against; the instance default when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub protocol_adapter_id: Option<String>,
        /// API type or method to operation; `<protocol_adapter_id>/<operation_id>`
        /// names another client of the instance.
        #[serde(default)]
        pub operations: BTreeMap<String, String>,
        #[serde(default)]
        pub provider_options: BTreeMap<String, Value>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        pub canonical_fields: BTreeMap<String, CanonicalFieldMapping>,
        #[serde(default)]
        pub request_rules: Vec<RequestRule>,
        #[serde(default)]
        pub remove_api_types: BTreeSet<String>,
        #[serde(default)]
        pub remove_features: BTreeSet<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        pub capability_limits: BTreeMap<String, u64>,
        /// The video generation contract this channel and adapter honor; it
        /// replaces the model driver's vendor contract for this provider.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub video_generation: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub estimated_latency_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub latency_class: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub cost_class: Option<String>,
        }
    };
}

define_provider_rule!(ProviderExactRule, { pub id: String, });
define_provider_rule!(
    ProviderPatternRule,
    {
        #[serde(rename = "match")]
        pub match_rule: MatchRule,
    }
);

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct ProviderRuleAction {
    pub exclude: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol_adapter_id: Option<String>,
    pub operations: BTreeMap<String, String>,
    pub provider_options: BTreeMap<String, Value>,
    pub canonical_fields: BTreeMap<String, CanonicalFieldMapping>,
    pub request_rules: Vec<RequestRule>,
    /// Resolved from `model_pricing`; rules never declare it inline.
    pub pricing: Option<Pricing>,
    pub remove_api_types: BTreeSet<String>,
    pub remove_features: BTreeSet<String>,
    pub capability_limits: BTreeMap<String, u64>,
    pub video_generation: Option<Value>,
    pub estimated_latency_ms: Option<u64>,
    pub latency_class: Option<String>,
    pub cost_class: Option<String>,
}

macro_rules! provider_rule_action {
    ($rule:expr) => {
        ProviderRuleAction {
            exclude: $rule.exclude,
            protocol_adapter_id: $rule.protocol_adapter_id.clone(),
            operations: $rule.operations.clone(),
            provider_options: $rule.provider_options.clone(),
            canonical_fields: $rule.canonical_fields.clone(),
            request_rules: $rule.request_rules.clone(),
            pricing: None,
            remove_api_types: $rule.remove_api_types.clone(),
            remove_features: $rule.remove_features.clone(),
            capability_limits: $rule.capability_limits.clone(),
            video_generation: $rule.video_generation.clone(),
            estimated_latency_ms: $rule.estimated_latency_ms,
            latency_class: $rule.latency_class.clone(),
            cost_class: $rule.cost_class.clone(),
        }
    };
}

impl ProviderRuleAction {
    pub(crate) fn narrow(
        &self,
        api_types: &BTreeSet<String>,
        capabilities: &BTreeMap<String, Value>,
    ) -> NarrowedCapabilities {
        let mut capabilities = capabilities.clone();
        if let Some(contract) = &self.video_generation {
            capabilities.insert(
                crate::video::VIDEO_CONTRACT_CAPABILITY.to_string(),
                contract.clone(),
            );
        }
        for (name, limit) in &self.capability_limits {
            capabilities.entry(name.clone()).or_insert_with(|| Value::from(*limit));
        }
        NarrowedCapabilities {
            api_types: api_types
                .difference(&self.remove_api_types)
                .cloned()
                .collect(),
            capabilities: capabilities
                .iter()
                .filter(|(name, _)| !self.remove_features.contains(*name))
                .map(|(name, value)| {
                    let narrowed = self
                        .capability_limits
                        .get(name)
                        .and_then(|limit| {
                            value
                                .as_u64()
                                .map(|current| Value::from(current.min(*limit)))
                        })
                        .unwrap_or_else(|| value.clone());
                    (name.clone(), narrowed)
                })
                .collect(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct NarrowedCapabilities {
    pub api_types: BTreeSet<String>,
    pub capabilities: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RequestRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<MatchRule>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub canonical_fields: BTreeMap<String, CanonicalFieldMapping>,
    #[serde(default)]
    pub defaults: BTreeMap<String, Value>,
    #[serde(default)]
    pub set: BTreeMap<String, Value>,
    #[serde(default)]
    pub remove: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProviderVariantRule {
    pub model_driver: String,
    pub variant: String,
    #[serde(rename = "match")]
    pub match_rule: MatchRule,
    #[serde(default)]
    pub provider_options: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KnownProviderCatalog {
    #[serde(default)]
    pub exchange_rates: Option<ExchangeRates>,
    pub format: String,
    pub schema_version: u32,
    pub schema_revision: u32,
    pub revision_seq: u64,
    pub catalog_id: String,
    #[serde(default)]
    pub providers: Vec<KnownProvider>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KnownProvider {
    pub provider_profile_id: String,
    pub display_name: String,
    pub base_url: String,
    /// The default protocol client.
    pub protocol_adapter_id: String,
    /// Further protocol clients this Provider's rules may bind, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_protocol_adapters: Vec<KnownProviderProtocolAdapter>,
    /// The provider state namespace every client of this Provider writes;
    /// each client's own namespace when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_namespace: Option<String>,
    pub discovery_behavior_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamic_login_behavior_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_behavior_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_rules_id: Option<String>,
    pub credential: ProviderCredentialDescriptor,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub credential_variants: Vec<ProviderCredentialDescriptor>,
    pub connection: ProviderConnectionSchema,
    #[serde(default)]
    pub ui_hints: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KnownProviderProtocolAdapter {
    pub id: String,
    /// How the instance secret is presented to this client; the client's
    /// own credential contract when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<ProviderCredentialDescriptor>,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProviderCredentialKind {
    Bearer,
    NamedHeader,
    FalKey,
    GlmJwt,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProviderCredentialDescriptor {
    pub kind: ProviderCredentialKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_name: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProviderFieldMode {
    Unsupported,
    Optional,
    Required,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProviderFieldSchema {
    pub mode: ProviderFieldMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_values: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProviderConnectionSchema {
    pub region: ProviderFieldSchema,
    pub workspace: ProviderFieldSchema,
    pub account: ProviderFieldSchema,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_region: Option<ProviderFieldSchema>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub region_base_urls: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub operation_base_urls: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ResolvedProviderConfiguration {
    pub provider_profile_id: String,
    pub display_name: String,
    pub default_base_url: String,
    pub credential: ProviderCredentialDescriptor,
    pub credential_variants: Vec<ProviderCredentialDescriptor>,
    pub connection: ProviderConnectionSchema,
    pub protocol_adapter_id: String,
    pub extra_protocol_adapters: Vec<KnownProviderProtocolAdapter>,
    pub state_namespace: Option<String>,
    pub discovery_behavior_id: String,
    pub dynamic_login_behavior_id: Option<String>,
    pub connection_behavior_id: Option<String>,
    pub provider_rules_id: String,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ProviderRuleMatchKind {
    Exact,
    Pattern,
}
#[derive(Clone, Debug)]
pub(crate) struct ResolvedProviderRule {
    pub catalog_revision_seq: u64,
    #[cfg(test)]
    pub match_kind: ProviderRuleMatchKind,
    #[cfg(test)]
    pub trace: Option<crate::matching::MatchTrace>,
    pub action: ProviderRuleAction,
    pub(super) compiled: CompiledProviderRule,
}

impl ResolvedProviderRule {
    pub(crate) fn matching_request_rules(&self, context: &MatchContext) -> Vec<&RequestRule> {
        self.action
            .request_rules
            .iter()
            .zip(&self.compiled.request_conditions)
            .filter_map(|(rule, condition)| {
                condition
                    .as_ref()
                    .is_none_or(|condition| condition.matches(context))
                    .then_some(rule)
            })
            .collect()
    }

    pub(crate) fn price_for(&self, context: &MatchContext) -> Option<f64> {
        let pricing = self.action.pricing.as_ref()?;
        pricing
            .rules
            .iter()
            .zip(&self.compiled.pricing_rules)
            .find_map(|(rule, condition)| condition.matches(context).then_some(rule.amount))
            .or(pricing.amount)
            .or(pricing.estimated_cost)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ResolvedModelSemantics {
    pub catalog_revision_seq: u64,
    pub semantics: ModelSemantics,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelIdentity {
    pub model_driver_id: String,
    pub model_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ModelMatchFailure {
    NoMatch,
    Ambiguous {
        candidates: Vec<ModelIdentity>,
    },
    InvalidProviderMatch {
        model_driver_id: String,
        model_id: String,
    },
    InvalidOverride {
        target: String,
    },
    UnresolvedAlias,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ProviderModelMatch {
    Matched(ModelIdentity),
    NotHandled,
    Failed(ModelMatchFailure),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReportedCostPolicy {
    /// A three-letter currency, or a per-instance one with the `{host}`
    /// placeholder (the host of the instance's base URL), such as the
    /// `credit:{host}` of another AICC's Credit.
    pub currency: String,
    pub semantics: ReportedCostSemantics,
}

pub(crate) const REPORTED_COST_HOST_PLACEHOLDER: &str = "{host}";

impl ReportedCostPolicy {
    /// The currency an instance with this base URL reports its costs in.
    pub(crate) fn currency_for(&self, base_url: &str) -> Option<String> {
        if !self.currency.contains(REPORTED_COST_HOST_PLACEHOLDER) {
            return Some(self.currency.clone());
        }
        let host = reqwest::Url::parse(base_url)
            .ok()?
            .host_str()?
            .trim_end_matches('.')
            .to_ascii_lowercase();
        Some(self.currency.replace(REPORTED_COST_HOST_PLACEHOLDER, &host))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReportedCostSemantics {
    TotalRequestCost,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExchangeRates {
    pub source_url: String,
    pub observed_at_ms: i64,
    pub expires_at_ms: i64,
    pub usd_per_unit: BTreeMap<String, f64>,
}
