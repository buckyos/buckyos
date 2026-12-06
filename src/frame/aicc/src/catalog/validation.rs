use super::*;

pub(super) fn validate_model_driver(
    catalog: &ModelDriverCatalog,
    options: &CatalogBuildOptions,
) -> Result<(), CatalogBuildError> {
    validate_header(
        CatalogKind::ModelDriver,
        &catalog.model_driver_id,
        &catalog.format,
        MODEL_DRIVER_FORMAT,
        MODEL_DRIVER_SCHEMA_VERSION,
        MODEL_DRIVER_SUPPORTED_SCHEMA_REVISION,
        catalog.schema_version,
        catalog.schema_revision,
    )?;
    validate_required_features(
        &catalog.model_driver_id,
        &catalog.required_features,
        options,
    )?;
    if let Some(family) = &catalog.protocol_family_id {
        if catalog.schema_revision < 2 {
            return Err(CatalogBuildError::InvalidValue {
                owner: catalog.model_driver_id.clone(),
                field: "schema_revision",
                reason: "protocol_family_id requires schema_revision 2".to_owned(),
            });
        }
        validate_segment(&catalog.model_driver_id, "protocol_family_id", family)?;
    }
    validate_nonempty_strings(
        CatalogKind::ModelDriver,
        &catalog.model_driver_id,
        "models.id",
        catalog.models.iter().map(|rule| rule.id.as_str()),
    )?;
    validate_model_semantics(&catalog.model_driver_id, &catalog.defaults)?;
    validate_unique_nonempty(
        CatalogKind::ModelDriver,
        &catalog.model_driver_id,
        "specs.id",
        catalog.specs.iter().map(|spec| spec.id.as_str()),
    )?;
    for spec in &catalog.specs {
        validate_segment(&catalog.model_driver_id, "specs.id", &spec.id)?;
    }
    for rule in &catalog.models {
        let owner = format!("{} model {}", catalog.model_driver_id, rule.id);
        validate_llm_semantics(
            catalog,
            &owner,
            &catalog.defaults.overlay(&model_rule_semantics!(rule)),
        )?;
    }
    for (index, rule) in catalog.patterns.iter().enumerate() {
        let owner = format!("{} pattern {index}", catalog.model_driver_id);
        let semantics = catalog.defaults.overlay(&model_rule_semantics!(rule));
        validate_llm_semantics(catalog, &owner, &semantics)?;
        llm_pattern_ids(&owner, &rule.match_rule)?;
    }
    if catalog.defaults.llm.is_some()
        || catalog
            .defaults
            .api_types
            .as_ref()
            .is_some_and(|apis| apis.contains("llm"))
    {
        return Err(CatalogBuildError::InvalidValue {
            owner: catalog.model_driver_id.clone(),
            field: "defaults",
            reason: "LLM facts require an exact official model id".into(),
        });
    }
    Ok(())
}

pub(super) fn llm_pattern_ids(
    owner: &str,
    rule: &MatchRule,
) -> Result<Vec<String>, CatalogBuildError> {
    let values = match rule {
        MatchRule::Shorthand(id) => vec![Value::String(id.clone())],
        MatchRule::Object(fields) => match fields.get("origin_model_id") {
            Some(Value::Array(ids)) => ids.clone(),
            Some(id) => vec![id.clone()],
            None => vec![],
        },
    };
    let ids: Option<Vec<String>> = values
        .iter()
        .map(|id| {
            id.as_str()
                .filter(|id| !id.is_empty() && !id.contains(['*', '?', '\\', '[', ']']))
                .map(str::to_owned)
        })
        .collect();
    ids.filter(|ids| !ids.is_empty())
        .ok_or_else(|| CatalogBuildError::InvalidValue {
            owner: owner.into(),
            field: "patterns",
            reason: "LLM patterns must enumerate finite official model ids".into(),
        })
}

pub(super) fn validate_segment(
    owner: &str,
    field: &'static str,
    value: &str,
) -> Result<(), CatalogBuildError> {
    if value.is_empty()
        || family_segment(value) != value
        || !value
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
    {
        return Err(CatalogBuildError::InvalidValue {
            owner: owner.into(),
            field,
            reason: format!("invalid path segment `{value}`"),
        });
    }
    Ok(())
}

fn validate_llm_semantics(
    catalog: &ModelDriverCatalog,
    owner: &str,
    semantics: &ModelSemantics,
) -> Result<(), CatalogBuildError> {
    validate_model_semantics(owner, semantics)?;
    if semantics.exclude == Some(true) {
        return Ok(());
    }
    let is_llm = semantics
        .api_types
        .as_ref()
        .is_some_and(|apis| apis.contains("llm"));
    if is_llm != semantics.llm.is_some() {
        return Err(CatalogBuildError::InvalidValue {
            owner: owner.into(),
            field: "llm",
            reason: "each LLM model must declare specification bindings".into(),
        });
    }
    if let Some(llm) = &semantics.llm {
        if semantics
            .model_driver
            .as_ref()
            .is_some_and(|driver| driver != &catalog.model_driver_id)
        {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.into(),
                field: "model_driver",
                reason: "LLM ownership must remain in the declaring driver".into(),
            });
        }
        if let Some(family) = &llm.family_id {
            validate_segment(owner, "llm.family_id", family)?;
        }
        if catalog.schema_revision == 0 && !llm.additional_specs.is_empty() {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.into(),
                field: "llm.additional_specs",
                reason: "additional_specs requires schema_revision 1".into(),
            });
        }
        let efforts: BTreeSet<_> = llm.supported_efforts.iter().collect();
        if efforts.len() != llm.supported_efforts.len() || !efforts.contains(&llm.default_effort) {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.into(),
                field: "llm.supported_efforts",
                reason: "requires unique efforts including default_effort".into(),
            });
        }
        let mut bound_specs = BTreeSet::new();
        for (spec, effort, weight) in llm.spec_bindings() {
            if !catalog.specs.iter().any(|declared| declared.id == spec) {
                return Err(CatalogBuildError::UnknownReference {
                    owner: owner.into(),
                    field: "llm.spec_bindings.spec",
                    target: spec.into(),
                });
            }
            if !bound_specs.insert(spec) {
                return Err(CatalogBuildError::InvalidValue {
                    owner: owner.into(),
                    field: "llm.spec_bindings.spec",
                    reason: format!("duplicate specification binding `{spec}`"),
                });
            }
            if !efforts.contains(&effort) {
                return Err(CatalogBuildError::InvalidValue {
                    owner: owner.into(),
                    field: "llm.spec_bindings.effort",
                    reason: format!("{spec}: effort {} is not supported", effort.as_str()),
                });
            }
            if !weight.is_finite() || weight < 0.0 {
                return Err(CatalogBuildError::InvalidValue {
                    owner: owner.into(),
                    field: "llm.spec_bindings.weight",
                    reason: format!("{spec}: must be a finite non-negative number"),
                });
            }
        }
        if semantics
            .logical_mounts
            .as_ref()
            .is_some_and(|mounts| !mounts.is_empty())
        {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.into(),
                field: "logical_mounts",
                reason: "LLM task admission belongs to the logical tree".into(),
            });
        }
    }
    Ok(())
}

fn validate_model_semantics(
    owner: &str,
    semantics: &ModelSemantics,
) -> Result<(), CatalogBuildError> {
    if let Some(score) = semantics.quality_score {
        if !score.is_finite() || !(0.0..=1.0).contains(&score) {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "quality_score",
                reason: "must be a finite number between 0 and 1".to_owned(),
            });
        }
    }
    if let Some(capabilities) = &semantics.capabilities {
        for forbidden in ["availability", "deprecated", "remote_methods", "health"] {
            if capabilities.contains_key(forbidden) {
                return Err(CatalogBuildError::StaticDynamicBoundary {
                    owner: owner.to_owned(),
                    field: format!("capabilities.{forbidden}"),
                });
            }
        }
        if capabilities
            .get("max_images")
            .is_some_and(|value| value.as_u64().is_none_or(|limit| limit == 0))
        {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "capabilities.max_images",
                reason: "expected a positive image count ceiling".into(),
            });
        }
        if let Some(contract) = capabilities.get(crate::video::VIDEO_CONTRACT_CAPABILITY) {
            validate_video_contract(owner, contract)?;
        }
        validate_input_limits(owner, capabilities)?;
    }
    if let Some(mappings) = &semantics.canonical_fields {
        validate_canonical_fields(owner, mappings)?;
    }
    Ok(())
}

/// The input ceilings `route.resolve` hands callers (`media_fit::limit_keys`)
/// are positive integers, and `<kind>.mime_types` is a list of MIME types of
/// that kind.
fn validate_input_limits(
    owner: &str,
    capabilities: &BTreeMap<String, Value>,
) -> Result<(), CatalogBuildError> {
    for key in buckyos_api::media_fit::limit_keys::ALL {
        if capabilities
            .get(*key)
            .is_some_and(|value| value.as_u64().is_none_or(|limit| limit == 0))
        {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "capabilities",
                reason: format!("{key} must be a positive integer"),
            });
        }
    }
    for kind in buckyos_api::media_fit::MIME_TYPE_KINDS {
        let key = buckyos_api::media_fit::mime_types_key(kind);
        let Some(value) = capabilities.get(&key) else {
            continue;
        };
        let valid = value.as_array().is_some_and(|mimes| {
            !mimes.is_empty()
                && mimes.iter().all(|mime| {
                    mime.as_str().is_some_and(|mime| {
                        mime.split_once('/').is_some_and(|(top, sub)| {
                            !sub.is_empty()
                                && mime == mime.to_ascii_lowercase()
                                && match *kind {
                                    "document" => true,
                                    kind => top == kind,
                                }
                        })
                    })
                })
        });
        if !valid {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "capabilities",
                reason: format!("{key} must be a non-empty list of lowercase {kind} MIME types"),
            });
        }
    }
    Ok(())
}

pub(super) fn validate_provider_rules(
    catalog: &ProviderRulesCatalog,
) -> Result<(), CatalogBuildError> {
    for (model, routes) in &catalog.server_default_routes {
        if model.is_empty()
            || model.contains(['*', '?', '@', ':'])
            || model.chars().any(char::is_whitespace)
            || routes.iter().any(|route| {
                !route.starts_with("llm.")
                    || route.len() <= 4
                    || !route.bytes().all(|value| {
                        value.is_ascii_lowercase()
                            || value.is_ascii_digit()
                            || b"._-".contains(&value)
                    })
            })
        {
            return Err(CatalogBuildError::InvalidValue {
                owner: catalog.provider_profile_id.clone(),
                field: "server_default_routes",
                reason: "requires explicit model IDs mapped to LLM task paths".into(),
            });
        }
    }
    if catalog.reported_cost.as_ref().is_some_and(|policy| {
        let per_instance = policy
            .currency
            .split_once(REPORTED_COST_HOST_PLACEHOLDER)
            .is_some_and(|(prefix, suffix)| {
                !prefix.is_empty()
                    && suffix.is_empty()
                    && prefix.bytes().all(|b| b.is_ascii_lowercase() || b == b':')
            });
        !per_instance
            && (policy.currency.len() != 3
                || !policy.currency.bytes().all(|b| b.is_ascii_uppercase()))
    }) {
        return Err(CatalogBuildError::InvalidValue {
            owner: catalog.provider_profile_id.clone(),
            field: "reported_cost.currency",
            reason: "requires a three-letter uppercase currency or a `<prefix>:{host}` one".into(),
        });
    }
    validate_header(
        CatalogKind::ProviderRules,
        &catalog.provider_profile_id,
        &catalog.format,
        PROVIDER_RULES_FORMAT,
        PROVIDER_RULES_SCHEMA_VERSION,
        PROVIDER_RULES_SUPPORTED_SCHEMA_REVISION,
        catalog.schema_version,
        catalog.schema_revision,
    )?;
    validate_unique_nonempty(
        CatalogKind::ProviderRules,
        &catalog.provider_profile_id,
        "static_inventory_models",
        catalog.static_inventory_models.iter().map(String::as_str),
    )?;
    validate_nonempty_strings(
        CatalogKind::ProviderRules,
        &catalog.provider_profile_id,
        "model_driver_overrides.provider_model_id",
        catalog.model_driver_overrides.keys().map(String::as_str),
    )?;
    validate_nonempty_strings(
        CatalogKind::ProviderRules,
        &catalog.provider_profile_id,
        "model_driver_overrides.target",
        catalog.model_driver_overrides.values().map(String::as_str),
    )?;
    if catalog.schema_revision == 0 && !catalog.static_inventory_models.is_empty() {
        return Err(CatalogBuildError::InvalidValue {
            owner: catalog.provider_profile_id.clone(),
            field: "schema_revision",
            reason: "static_inventory_models requires schema_revision 1".to_owned(),
        });
    }
    if catalog.schema_revision == 0 && !catalog.access_rules.is_empty() {
        return Err(CatalogBuildError::InvalidValue {
            owner: catalog.provider_profile_id.clone(),
            field: "schema_revision",
            reason: "access_rules requires schema_revision 1".to_owned(),
        });
    }
    validate_nonempty_strings(
        CatalogKind::ProviderRules,
        &catalog.provider_profile_id,
        "models.id",
        catalog.models.iter().map(|rule| rule.id.as_str()),
    )?;
    for rule in &catalog.models {
        validate_provider_rule_data(&catalog.provider_profile_id, rule)?;
    }
    for rule in &catalog.patterns {
        validate_provider_rule_data(&catalog.provider_profile_id, rule)?;
    }
    let names_clients = catalog
        .models
        .iter()
        .map(|rule| (rule.protocol_adapter_id.as_ref(), &rule.operations))
        .chain(
            catalog
                .patterns
                .iter()
                .map(|rule| (rule.protocol_adapter_id.as_ref(), &rule.operations)),
        )
        .any(|(adapter, operations)| {
            adapter.is_some() || operations.values().any(|value| value.contains('/'))
        });
    if let Some(prefixes) = &catalog.model_driver_vendor_prefixes {
        if catalog.schema_revision < 2 {
            return Err(CatalogBuildError::InvalidValue {
                owner: catalog.provider_profile_id.clone(),
                field: "schema_revision",
                reason: "model_driver_vendor_prefixes requires schema_revision 2".to_owned(),
            });
        }
        if let Some(vendor) = prefixes.keys().find(|vendor| {
            vendor.is_empty() || vendor.contains('/') || vendor.to_ascii_lowercase() != **vendor
        }) {
            return Err(CatalogBuildError::InvalidValue {
                owner: catalog.provider_profile_id.clone(),
                field: "model_driver_vendor_prefixes.vendor",
                reason: format!("`{vendor}` must be a lowercase prefix without `/`"),
            });
        }
    }
    if catalog.schema_revision < 3 && catalog.auto_server_defaults {
        return Err(CatalogBuildError::InvalidValue {
            owner: catalog.provider_profile_id.clone(),
            field: "schema_revision",
            reason: "auto_server_defaults requires schema_revision 3".to_owned(),
        });
    }
    if catalog.schema_revision < 2 && names_clients {
        return Err(CatalogBuildError::InvalidValue {
            owner: catalog.provider_profile_id.clone(),
            field: "schema_revision",
            reason: "protocol_adapter_id and qualified operations require schema_revision 2"
                .to_owned(),
        });
    }
    for variant in catalog
        .variants
        .iter()
        .chain(catalog.model_variants.values().flatten())
    {
        validate_nonempty_field(
            CatalogKind::ProviderRules,
            &catalog.provider_profile_id,
            "variants.model_driver",
            &variant.model_driver,
        )?;
        validate_nonempty_field(
            CatalogKind::ProviderRules,
            &catalog.provider_profile_id,
            "variants.variant",
            &variant.variant,
        )?;
    }
    Ok(())
}

trait ProviderRuleValidation {
    fn protocol_adapter_id(&self) -> Option<&String>;
    fn operations(&self) -> &BTreeMap<String, String>;
    fn request_rules(&self) -> &[RequestRule];
    fn canonical_fields(&self) -> &BTreeMap<String, crate::canonical::CanonicalFieldMapping>;
    fn remove_api_types(&self) -> &BTreeSet<String>;
    fn remove_features(&self) -> &BTreeSet<String>;
    fn capability_limits(&self) -> &BTreeMap<String, u64>;
    fn video_generation(&self) -> Option<&Value>;
}

macro_rules! impl_provider_rule_validation {
    ($type:ty) => {
        impl ProviderRuleValidation for $type {
            fn protocol_adapter_id(&self) -> Option<&String> {
                self.protocol_adapter_id.as_ref()
            }
            fn operations(&self) -> &BTreeMap<String, String> {
                &self.operations
            }
            fn request_rules(&self) -> &[RequestRule] {
                &self.request_rules
            }
            fn canonical_fields(
                &self,
            ) -> &BTreeMap<String, crate::canonical::CanonicalFieldMapping> {
                &self.canonical_fields
            }
            fn remove_api_types(&self) -> &BTreeSet<String> {
                &self.remove_api_types
            }
            fn capability_limits(&self) -> &BTreeMap<String, u64> {
                &self.capability_limits
            }
            fn remove_features(&self) -> &BTreeSet<String> {
                &self.remove_features
            }
            fn video_generation(&self) -> Option<&Value> {
                self.video_generation.as_ref()
            }
        }
    };
}

impl_provider_rule_validation!(ProviderExactRule);
impl_provider_rule_validation!(ProviderPatternRule);

fn validate_video_contract(owner: &str, contract: &Value) -> Result<(), CatalogBuildError> {
    serde_json::from_value::<crate::video::VideoGenerationContract>(contract.clone())
        .map_err(|error| error.to_string())
        .and_then(|contract| contract.validate())
        .map_err(|reason| CatalogBuildError::InvalidValue {
            owner: owner.to_owned(),
            field: "video_generation",
            reason,
        })
}

fn validate_provider_rule_data(
    owner: &str,
    rule: &impl ProviderRuleValidation,
) -> Result<(), CatalogBuildError> {
    if let Some(contract) = rule.video_generation() {
        validate_video_contract(owner, contract)?;
    }
    for (key, value) in rule.capability_limits() {
        let media_limit = buckyos_api::media_fit::limit_keys::ALL.contains(&key.as_str());
        if *value == 0
            || !(media_limit
                || matches!(
                    key.as_str(),
                    "max_output_tokens"
                        | "decision.max_questions"
                        | "decision.max_options"
                        | "decision.max_levels"
                        | "decision.max_input_bytes"
                        | "decision.max_state_question_bytes"
                ))
        {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "capability_limits",
                reason: "expected a positive, supported capacity ceiling".into(),
            });
        }
    }
    for (key, value) in rule.operations() {
        if key.trim().is_empty() || value.trim().is_empty() {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "operations",
                reason: "keys and operation names must be non-empty".to_owned(),
            });
        }
        if value.contains('/') && crate::protocol::BindingRef::parse_qualified(value).is_none() {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "operations",
                reason: format!(
                    "{value:?} must be an operation ID or <protocol_adapter_id>/<operation_id>"
                ),
            });
        }
    }
    if rule
        .protocol_adapter_id()
        .is_some_and(|adapter| adapter.trim().is_empty() || adapter.contains('/'))
    {
        return Err(CatalogBuildError::InvalidValue {
            owner: owner.to_owned(),
            field: "protocol_adapter_id",
            reason: "expected a protocol adapter ID".to_owned(),
        });
    }
    for request_rule in rule.request_rules() {
        for pointer in &request_rule.remove {
            if !valid_json_pointer(pointer) {
                return Err(CatalogBuildError::InvalidValue {
                    owner: owner.to_owned(),
                    field: "request_rules.remove",
                    reason: format!("invalid normalized JSON Pointer {pointer:?}"),
                });
            }
        }
        validate_canonical_fields(owner, &request_rule.canonical_fields)?;
    }
    validate_canonical_fields(owner, rule.canonical_fields())?;
    for value in rule.remove_api_types().iter().chain(rule.remove_features()) {
        if value.trim().is_empty() {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "remove_api_types/remove_features",
                reason: "entries must be non-empty".to_owned(),
            });
        }
    }
    Ok(())
}

fn validate_canonical_fields(
    owner: &str,
    mappings: &BTreeMap<String, crate::canonical::CanonicalFieldMapping>,
) -> Result<(), CatalogBuildError> {
    for (pointer, mapping) in mappings {
        if pointer.is_empty() || !valid_json_pointer(pointer) {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "canonical_fields",
                reason: format!("field key must be a non-empty JSON Pointer: {pointer:?}"),
            });
        }
        mapping
            .validate()
            .map_err(|reason| CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "canonical_fields",
                reason: format!("invalid mapping for {pointer:?}: {reason}"),
            })?;
    }
    Ok(())
}

pub(crate) fn validate_pricing(owner: &str, pricing: &Pricing) -> Result<(), CatalogBuildError> {
    if pricing.currency.trim().is_empty() {
        return Err(CatalogBuildError::InvalidValue {
            owner: owner.to_owned(),
            field: "pricing.currency",
            reason: "must be non-empty".to_owned(),
        });
    }
    if (pricing.amount.is_some() && pricing.unit.is_none())
        || (!pricing.has_token_rates()
            && pricing.unit.is_none()
            && pricing.estimated_cost.is_none())
        || (pricing.has_token_rates() && pricing.unit.is_some())
    {
        return Err(CatalogBuildError::InvalidValue {
            owner: owner.to_owned(),
            field: "pricing",
            reason: "declare token rates (including tiers) or unit billing; amount requires unit"
                .into(),
        });
    }
    if !pricing.addons.is_empty()
        && ((pricing.unit.is_none() && !pricing.has_token_rates())
            || pricing
                .addons
                .iter()
                .any(|addon| !addon.amount.is_finite() || addon.amount < 0.0))
    {
        return Err(CatalogBuildError::InvalidValue {
            owner: owner.to_owned(),
            field: "pricing.addons",
            reason: "add-ons extend token or unit billing with finite non-negative amounts"
                .into(),
        });
    }
    let ratio_ok = |input: Option<f64>,
                    cache: Option<f64>,
                    write: Option<f64>,
                    write_1h: Option<f64>|
     -> Result<(), CatalogBuildError> {
        let Some(input) = input.filter(|v| *v > 0.0) else {
            return Ok(());
        };
        let anomalous = cache.is_some_and(|v| v > input)
            || write.is_some_and(|v| v / input > 10.0)
            || write_1h.is_some_and(|v| v / input > 10.0);
        if anomalous
            && pricing
                .ratio_exception
                .as_deref()
                .is_none_or(|reason| reason.trim().is_empty())
        {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.into(),
                field: "pricing.ratio_exception",
                reason: "unusual token price ratios require an explicit explanation".into(),
            });
        }
        Ok(())
    };
    ratio_ok(
        pricing.input_token,
        pricing.cache_input_token,
        pricing.cache_write_input_token,
        pricing.cache_write_1h_input_token,
    )?;
    for (input, cache, write, write_1h) in pricing
        .tiers
        .iter()
        .flat_map(|t| &t.steps)
        .map(|s| {
            (
                s.input_token,
                s.cache_input_token,
                s.cache_write_input_token,
                s.cache_write_1h_input_token,
            )
        })
        .chain(pricing.time_windows.iter().map(|s| {
            (
                s.input_token,
                s.cache_input_token,
                s.cache_write_input_token,
                s.cache_write_1h_input_token,
            )
        }))
    {
        ratio_ok(
            input.or(pricing.input_token),
            cache.or(pricing.cache_input_token),
            write.or(pricing.cache_write_input_token),
            write_1h.or(pricing.cache_write_1h_input_token),
        )?;
    }
    if pricing
        .source_url
        .as_deref()
        .is_some_and(|url| !url.starts_with("https://"))
        || pricing
            .verified_at
            .as_deref()
            .is_some_and(|date| date.trim().is_empty())
    {
        return Err(CatalogBuildError::InvalidValue {
            owner: owner.into(),
            field: "pricing.source_url/verified_at",
            reason: "invalid pricing provenance".into(),
        });
    }
    for (field, amount) in [
        ("input_token", pricing.input_token),
        ("output_token", pricing.output_token),
        ("cache_input_token", pricing.cache_input_token),
        ("cache_write_input_token", pricing.cache_write_input_token),
        (
            "cache_write_1h_input_token",
            pricing.cache_write_1h_input_token,
        ),
        ("audio_input_token", pricing.audio_input_token),
        ("image_input_token", pricing.image_input_token),
        ("video_input_token", pricing.video_input_token),
        ("audio_output_token", pricing.audio_output_token),
        ("image_output_token", pricing.image_output_token),
        ("video_output_token", pricing.video_output_token),
        ("estimated_cost", pricing.estimated_cost),
        ("amount", pricing.amount),
    ] {
        if amount.is_some_and(|amount| !amount.is_finite() || amount < 0.0) {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "pricing",
                reason: format!("{field} must be finite and non-negative"),
            });
        }
    }
    for rule in &pricing.rules {
        ratio_ok(
            rule.input_token.or(pricing.input_token),
            rule.cache_input_token.or(pricing.cache_input_token),
            rule.cache_write_input_token
                .or(pricing.cache_write_input_token),
            rule.cache_write_1h_input_token
                .or(pricing.cache_write_1h_input_token),
        )?;
        if !rule.amount.is_finite() || rule.amount < 0.0 {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "pricing.rules.amount",
                reason: "must be finite and non-negative".to_owned(),
            });
        }
        for (field, amount) in [
            ("input_token", rule.input_token),
            ("output_token", rule.output_token),
            ("cache_input_token", rule.cache_input_token),
            ("cache_write_input_token", rule.cache_write_input_token),
            (
                "cache_write_1h_input_token",
                rule.cache_write_1h_input_token,
            ),
            ("audio_input_token", rule.audio_input_token),
            ("image_input_token", rule.image_input_token),
            ("video_input_token", rule.video_input_token),
            ("audio_output_token", rule.audio_output_token),
            ("image_output_token", rule.image_output_token),
            ("video_output_token", rule.video_output_token),
        ] {
            if amount.is_some_and(|amount| !amount.is_finite() || amount < 0.0) {
                return Err(CatalogBuildError::InvalidValue {
                    owner: owner.to_owned(),
                    field: "pricing.rules",
                    reason: format!("{field} must be finite and non-negative"),
                });
            }
        }
        let billed_by_token = [
            rule.input_token,
            rule.output_token,
            rule.cache_input_token,
            rule.cache_write_input_token,
            rule.cache_write_1h_input_token,
            rule.audio_input_token,
            rule.image_input_token,
            rule.video_input_token,
            rule.audio_output_token,
            rule.image_output_token,
            rule.video_output_token,
        ]
        .iter()
        .any(Option::is_some);
        if billed_by_token && rule.unit.is_some() {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "pricing.rules",
                reason: "token rates and unit billing are mutually exclusive".to_owned(),
            });
        }
    }
    if let Some(tiers) = &pricing.tiers {
        validate_pricing_tiers(owner, tiers)?;
    }
    validate_pricing_time_windows(owner, &pricing.time_windows)?;
    Ok(())
}

fn parse_validate_clock(value: &str) -> Option<i64> {
    let (hour, minute) = value.trim().split_once(':')?;
    let hour: i64 = hour.trim().parse().ok()?;
    let minute: i64 = minute.trim().parse().ok()?;
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) {
        return None;
    }
    Some(hour * 60 + minute)
}

/// Half-open [start, end) minute intervals; a window that wraps past midnight is split.
fn time_window_intervals(window: &PricingTimeWindow) -> Vec<(i64, i64)> {
    let (Some(from), Some(to)) = (
        parse_validate_clock(&window.from),
        parse_validate_clock(&window.to),
    ) else {
        return Vec::new();
    };
    if from < to {
        vec![(from, to)]
    } else {
        vec![(from, 1440), (0, to)]
    }
}

fn time_window_days_overlap(a: Option<&[PricingWeekday]>, b: Option<&[PricingWeekday]>) -> bool {
    match (a, b) {
        (None, _) | (_, None) => true,
        (Some(a), Some(b)) => a.iter().any(|day| b.contains(day)),
    }
}

fn time_windows_overlap(a: &PricingTimeWindow, b: &PricingTimeWindow) -> bool {
    if !time_window_days_overlap(a.days.as_deref(), b.days.as_deref()) {
        return false;
    }
    for (a_start, a_end) in time_window_intervals(a) {
        for (b_start, b_end) in time_window_intervals(b) {
            if a_start < b_end && b_start < a_end {
                return true;
            }
        }
    }
    false
}

fn validate_pricing_time_windows(
    owner: &str,
    windows: &[PricingTimeWindow],
) -> Result<(), CatalogBuildError> {
    let invalid = |reason: String| CatalogBuildError::InvalidValue {
        owner: owner.to_owned(),
        field: "pricing.time_windows",
        reason,
    };
    // Comparing windows expressed in different local clocks would be ambiguous, so a
    // single pricing may only declare windows on one clock.
    if let Some(first) = windows.first() {
        if windows
            .iter()
            .any(|window| window.utc_offset_minutes != first.utc_offset_minutes)
        {
            return Err(invalid(
                "all time_windows must share one utc_offset_minutes".to_owned(),
            ));
        }
    }
    for (index, window) in windows.iter().enumerate() {
        if parse_validate_clock(&window.from).is_none() {
            return Err(invalid(format!("windows[{index}].from must be HH:MM")));
        }
        if parse_validate_clock(&window.to).is_none() {
            return Err(invalid(format!("windows[{index}].to must be HH:MM")));
        }
        if parse_validate_clock(&window.from) == parse_validate_clock(&window.to) {
            return Err(invalid(format!("windows[{index}] must not be empty")));
        }
        if !(-1440..1440).contains(&window.utc_offset_minutes) {
            return Err(invalid(format!(
                "windows[{index}].utc_offset_minutes out of range"
            )));
        }
        if window.days.as_ref().is_some_and(|days| days.is_empty()) {
            return Err(invalid(format!("windows[{index}].days must not be empty")));
        }
        let declares_override = window.input_token.is_some()
            || window.output_token.is_some()
            || window.cache_input_token.is_some()
            || [
                window.cache_write_input_token,
                window.cache_write_1h_input_token,
                window.audio_input_token,
                window.image_input_token,
                window.video_input_token,
                window.audio_output_token,
                window.image_output_token,
                window.video_output_token,
            ]
            .iter()
            .any(Option::is_some)
            || window.unit.is_some()
            || window.amount.is_some();
        if !declares_override {
            return Err(invalid(format!(
                "windows[{index}] declares no price override"
            )));
        }
        for (field, amount) in [
            ("input_token", window.input_token),
            ("output_token", window.output_token),
            ("cache_input_token", window.cache_input_token),
            ("cache_write_input_token", window.cache_write_input_token),
            (
                "cache_write_1h_input_token",
                window.cache_write_1h_input_token,
            ),
            ("audio_input_token", window.audio_input_token),
            ("image_input_token", window.image_input_token),
            ("video_input_token", window.video_input_token),
            ("audio_output_token", window.audio_output_token),
            ("image_output_token", window.image_output_token),
            ("video_output_token", window.video_output_token),
            ("amount", window.amount),
        ] {
            if amount.is_some_and(|amount| !amount.is_finite() || amount < 0.0) {
                return Err(invalid(format!(
                    "windows[{index}].{field} must be finite and non-negative"
                )));
            }
        }
        let billed_by_token = [
            window.input_token,
            window.output_token,
            window.cache_input_token,
            window.cache_write_input_token,
            window.cache_write_1h_input_token,
            window.audio_input_token,
            window.image_input_token,
            window.video_input_token,
            window.audio_output_token,
            window.image_output_token,
            window.video_output_token,
        ]
        .iter()
        .any(Option::is_some);
        if billed_by_token && window.unit.is_some() {
            return Err(invalid(format!(
                "windows[{index}]: token rates and unit billing are mutually exclusive"
            )));
        }
    }
    for i in 0..windows.len() {
        for j in (i + 1)..windows.len() {
            if time_windows_overlap(&windows[i], &windows[j]) {
                return Err(invalid(format!(
                    "windows[{i}] and windows[{j}] overlap; matches would be ambiguous"
                )));
            }
        }
    }
    Ok(())
}

fn validate_pricing_tiers(owner: &str, tiers: &PricingTiers) -> Result<(), CatalogBuildError> {
    if tiers.steps.is_empty() {
        return Err(CatalogBuildError::InvalidValue {
            owner: owner.to_owned(),
            field: "pricing.tiers.steps",
            reason: "must declare at least one step".to_owned(),
        });
    }
    let invalid = |reason: String| CatalogBuildError::InvalidValue {
        owner: owner.to_owned(),
        field: "pricing.tiers",
        reason,
    };
    let mut previous: Option<u64> = None;
    for (index, step) in tiers.steps.iter().enumerate() {
        for (name, amount) in [
            ("input_token", step.input_token),
            ("output_token", step.output_token),
            ("cache_input_token", step.cache_input_token),
            ("cache_write_input_token", step.cache_write_input_token),
            (
                "cache_write_1h_input_token",
                step.cache_write_1h_input_token,
            ),
            ("audio_input_token", step.audio_input_token),
            ("image_input_token", step.image_input_token),
            ("video_input_token", step.video_input_token),
            ("audio_output_token", step.audio_output_token),
            ("image_output_token", step.image_output_token),
            ("video_output_token", step.video_output_token),
            ("amount", step.amount),
        ] {
            if amount.is_some_and(|amount| !amount.is_finite() || amount < 0.0) {
                return Err(invalid(format!(
                    "steps[{index}]: {name} must be finite and non-negative"
                )));
            }
        }
        let billed_by_token = [
            step.input_token,
            step.output_token,
            step.cache_input_token,
            step.cache_write_input_token,
            step.cache_write_1h_input_token,
            step.audio_input_token,
            step.image_input_token,
            step.video_input_token,
            step.audio_output_token,
            step.image_output_token,
            step.video_output_token,
        ]
        .iter()
        .any(Option::is_some);
        if billed_by_token && step.unit.is_some() {
            return Err(invalid(format!(
                "steps[{index}]: token rates and unit billing are mutually exclusive"
            )));
        }
        let is_last = index + 1 == tiers.steps.len();
        match step.up_to {
            None => {
                if !is_last {
                    return Err(invalid(format!(
                        "steps[{index}]: only the final step may omit up_to"
                    )));
                }
            }
            Some(bound) => {
                if previous.is_some_and(|previous| bound <= previous) {
                    return Err(invalid(format!(
                        "steps[{index}]: up_to must be strictly increasing"
                    )));
                }
                previous = Some(bound);
            }
        }
    }
    Ok(())
}

pub(super) fn validate_known_provider_catalog(
    catalog: &KnownProviderCatalog,
) -> Result<(), CatalogBuildError> {
    validate_header(
        CatalogKind::KnownProvider,
        &catalog.catalog_id,
        &catalog.format,
        KNOWN_PROVIDER_FORMAT,
        KNOWN_PROVIDER_SCHEMA_VERSION,
        KNOWN_PROVIDER_SUPPORTED_SCHEMA_REVISION,
        catalog.schema_version,
        catalog.schema_revision,
    )?;
    let mut profiles = BTreeSet::new();
    for provider in &catalog.providers {
        if catalog.schema_revision == 0
            && (!provider.credential_variants.is_empty()
                || !provider.connection.region_base_urls.is_empty()
                || !provider.connection.operation_base_urls.is_empty()
                || provider.connection.policy_region.is_some())
        {
            return Err(CatalogBuildError::InvalidValue {
                owner: catalog.catalog_id.clone(),
                field: "schema_revision",
                reason: "credential_variants, region_base_urls, operation_base_urls, and policy_region require schema_revision 1"
                    .to_owned(),
            });
        }
        for (field, value) in [
            (
                "providers.provider_profile_id",
                &provider.provider_profile_id,
            ),
            ("providers.display_name", &provider.display_name),
            ("providers.base_url", &provider.base_url),
            (
                "providers.protocol_adapter_id",
                &provider.protocol_adapter_id,
            ),
            (
                "providers.discovery_behavior_id",
                &provider.discovery_behavior_id,
            ),
        ] {
            validate_nonempty_field(
                CatalogKind::KnownProvider,
                &catalog.catalog_id,
                field,
                value,
            )?;
        }
        if !provider.base_url.starts_with("https://") && !provider.base_url.starts_with("http://") {
            return Err(CatalogBuildError::InvalidValue {
                owner: catalog.catalog_id.clone(),
                field: "providers.base_url",
                reason: "must use an http or https URL".to_owned(),
            });
        }
        if catalog.schema_revision < 2
            && (!provider.extra_protocol_adapters.is_empty() || provider.state_namespace.is_some())
        {
            return Err(CatalogBuildError::InvalidValue {
                owner: catalog.catalog_id.clone(),
                field: "schema_revision",
                reason: "extra_protocol_adapters and state_namespace require schema_revision 2"
                    .to_owned(),
            });
        }
        let names_client_bases = provider.protocol_adapter_base_url.is_some()
            || provider
                .extra_protocol_adapters
                .iter()
                .any(|extra| extra.base_url.is_some())
            || !provider.credential.required;
        if catalog.schema_revision < 3 && names_client_bases {
            return Err(CatalogBuildError::InvalidValue {
                owner: catalog.catalog_id.clone(),
                field: "schema_revision",
                reason: "client base_url templates and optional credentials require schema_revision 3"
                    .to_owned(),
            });
        }
        let validate_template = |field: &'static str, template: &str| {
            crate::protocol::validate_client_base_url_template(template).map_err(|error| {
                CatalogBuildError::InvalidValue {
                    owner: catalog.catalog_id.clone(),
                    field,
                    reason: error.to_string(),
                }
            })
        };
        if let Some(template) = &provider.protocol_adapter_base_url {
            validate_template("providers.protocol_adapter_base_url", template)?;
        }
        if let Some(signature) = &provider.software_signature {
            if catalog.schema_revision < 4 {
                return Err(CatalogBuildError::InvalidValue {
                    owner: catalog.catalog_id.clone(),
                    field: "schema_revision",
                    reason: "software_signature requires schema_revision 4".to_owned(),
                });
            }
            validate_template("providers.software_signature.url", &signature.url)?;
            if !signature.json_pointer.starts_with('/') {
                return Err(CatalogBuildError::InvalidValue {
                    owner: catalog.catalog_id.clone(),
                    field: "providers.software_signature.json_pointer",
                    reason: "must be a JSON Pointer starting with `/`".to_owned(),
                });
            }
        }
        let mut clients = BTreeSet::from([provider.protocol_adapter_id.as_str()]);
        for extra in &provider.extra_protocol_adapters {
            if let Some(template) = &extra.base_url {
                validate_template("providers.extra_protocol_adapters.base_url", template)?;
            }
            validate_nonempty_field(
                CatalogKind::KnownProvider,
                &catalog.catalog_id,
                "providers.extra_protocol_adapters.id",
                &extra.id,
            )?;
            if !clients.insert(extra.id.as_str()) {
                return Err(CatalogBuildError::InvalidValue {
                    owner: catalog.catalog_id.clone(),
                    field: "providers.extra_protocol_adapters",
                    reason: format!(
                        "protocol adapter {:?} is listed twice or repeats the default",
                        extra.id
                    ),
                });
            }
            if let Some(credential) = &extra.credential {
                validate_provider_credential(&catalog.catalog_id, credential)?;
                validate_client_credential_required(&catalog.catalog_id, credential)?;
            }
        }
        if let Some(namespace) = &provider.state_namespace {
            validate_nonempty_field(
                CatalogKind::KnownProvider,
                &catalog.catalog_id,
                "providers.state_namespace",
                namespace,
            )?;
        }
        validate_provider_configuration(&catalog.catalog_id, provider)?;
        if !profiles.insert(provider.provider_profile_id.as_str()) {
            return Err(CatalogBuildError::DuplicateKnownProvider {
                provider_profile_id: provider.provider_profile_id.clone(),
            });
        }
    }
    Ok(())
}

fn validate_provider_configuration(
    owner: &str,
    provider: &KnownProvider,
) -> Result<(), CatalogBuildError> {
    let mut credential_kinds = BTreeSet::new();
    for credential in std::iter::once(&provider.credential).chain(&provider.credential_variants) {
        if !credential_kinds.insert(credential.kind) {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "providers.credential_variants",
                reason: "credential kinds must be unique".to_owned(),
            });
        }
        validate_provider_credential(owner, credential)?;
    }
    for credential in &provider.credential_variants {
        validate_client_credential_required(owner, credential)?;
    }
    for (field, schema) in [
        ("providers.connection.region", &provider.connection.region),
        (
            "providers.connection.workspace",
            &provider.connection.workspace,
        ),
        ("providers.connection.account", &provider.connection.account),
    ] {
        if schema.mode == ProviderFieldMode::Unsupported
            && (schema.default_value.is_some() || !schema.allowed_values.is_empty())
        {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field,
                reason: "unsupported fields cannot define defaults or allowed values".to_owned(),
            });
        }
        let mut values = BTreeSet::new();
        for value in &schema.allowed_values {
            if value.trim().is_empty() || !values.insert(value) {
                return Err(CatalogBuildError::InvalidValue {
                    owner: owner.to_owned(),
                    field,
                    reason: "allowed values must be unique and non-empty".to_owned(),
                });
            }
        }
        if let Some(default) = schema.default_value.as_deref() {
            if default.trim().is_empty()
                || (!schema.allowed_values.is_empty()
                    && !schema.allowed_values.iter().any(|value| value == default))
            {
                return Err(CatalogBuildError::InvalidValue {
                    owner: owner.to_owned(),
                    field,
                    reason: "default must be non-empty and belong to allowed_values".to_owned(),
                });
            }
        }
    }
    for (region, base_url) in &provider.connection.region_base_urls {
        if region.trim().is_empty()
            || !provider
                .connection
                .region
                .allowed_values
                .iter()
                .any(|value| value == region)
        {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "providers.connection.region_base_urls",
                reason: "every region URL must name an allowed region".to_owned(),
            });
        }
        if !base_url.starts_with("https://") && !base_url.starts_with("http://") {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "providers.connection.region_base_urls",
                reason: "region base URLs must use http or https".to_owned(),
            });
        }
    }
    for (operation, base_url) in &provider.connection.operation_base_urls {
        if operation.trim().is_empty() {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "providers.connection.operation_base_urls",
                reason: "operation IDs must be non-empty".to_owned(),
            });
        }
        if !base_url.starts_with("https://") && !base_url.starts_with("http://") {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "providers.connection.operation_base_urls",
                reason: "operation base URLs must use http or https".to_owned(),
            });
        }
    }
    Ok(())
}

fn validate_client_credential_required(
    owner: &str,
    credential: &ProviderCredentialDescriptor,
) -> Result<(), CatalogBuildError> {
    if !credential.required {
        return Err(CatalogBuildError::InvalidValue {
            owner: owner.to_owned(),
            field: "providers.credential.required",
            reason: "only the Provider's own credential may be optional".to_owned(),
        });
    }
    Ok(())
}

fn validate_provider_credential(
    owner: &str,
    credential: &ProviderCredentialDescriptor,
) -> Result<(), CatalogBuildError> {
    match credential.kind {
        ProviderCredentialKind::NamedHeader => {
            if credential
                .header_name
                .as_deref()
                .is_none_or(|value| value.trim().is_empty())
            {
                return Err(CatalogBuildError::InvalidValue {
                    owner: owner.to_owned(),
                    field: "providers.credential.header_name",
                    reason: "named_header credentials require a non-empty header name".to_owned(),
                });
            }
        }
        _ if credential.header_name.is_some() => {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "providers.credential.header_name",
                reason: "is only valid for named_header credentials".to_owned(),
            });
        }
        _ => {}
    }
    Ok(())
}

fn validate_header(
    kind: CatalogKind,
    id: &str,
    format: &str,
    expected_format: &'static str,
    expected_schema_version: u32,
    supported_schema_revision: u32,
    schema_version: u32,
    schema_revision: u32,
) -> Result<(), CatalogBuildError> {
    validate_nonempty_field(kind, id, "catalog identity", id)?;
    if format != expected_format {
        return Err(CatalogBuildError::InvalidFormat {
            kind,
            id: id.to_owned(),
            expected: expected_format,
            actual: format.to_owned(),
        });
    }
    if schema_version != expected_schema_version || schema_revision > supported_schema_revision {
        return Err(CatalogBuildError::UnsupportedSchema {
            kind,
            id: id.to_owned(),
            schema_version,
            schema_revision,
        });
    }
    Ok(())
}

fn validate_required_features(
    owner: &str,
    required: &[String],
    options: &CatalogBuildOptions,
) -> Result<(), CatalogBuildError> {
    let mut seen = BTreeSet::new();
    for feature in required {
        if feature.trim().is_empty() || !seen.insert(feature) {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field: "required_features",
                reason: "features must be unique and non-empty".to_owned(),
            });
        }
        if !options.supported_features.contains(feature) {
            return Err(CatalogBuildError::UnsupportedFeature {
                owner: owner.to_owned(),
                feature: feature.clone(),
            });
        }
    }
    Ok(())
}

pub(super) fn validate_references(
    model_drivers: &BTreeMap<String, CompiledModelDriverCatalog>,
    provider_rules: &BTreeMap<String, CompiledProviderRulesCatalog>,
    known_providers: &BTreeMap<String, KnownProviderCatalog>,
) -> Result<(), CatalogBuildError> {
    for (owner, catalog) in model_drivers {
        for target in catalog
            .document
            .models
            .iter()
            .filter_map(|rule| rule.model_driver.as_ref())
            .chain(
                catalog
                    .document
                    .patterns
                    .iter()
                    .filter_map(|rule| rule.model_driver.as_ref()),
            )
            .chain(catalog.document.defaults.model_driver.as_ref())
        {
            require_model_driver(model_drivers, owner, "model_driver", target)?;
        }
    }
    for (owner, catalog) in provider_rules {
        for target in catalog
            .document
            .model_driver_vendor_prefixes
            .iter()
            .flat_map(BTreeMap::values)
        {
            require_model_driver(
                model_drivers,
                owner,
                "model_driver_vendor_prefixes.model_driver",
                target,
            )?;
        }
        for target in catalog.document.model_driver_overrides.values() {
            let (driver, model) =
                target
                    .split_once('/')
                    .ok_or_else(|| CatalogBuildError::InvalidValue {
                        owner: owner.clone(),
                        field: "model_driver_overrides.target",
                        reason: "requires <model_driver_id>/<model_id>".to_owned(),
                    })?;
            let driver_catalog =
                model_drivers
                    .get(driver)
                    .ok_or_else(|| CatalogBuildError::UnknownReference {
                        owner: owner.clone(),
                        field: "model_driver_overrides.target",
                        target: target.clone(),
                    })?;
            if !driver_catalog.exact_index.contains_key(model) {
                return Err(CatalogBuildError::UnknownReference {
                    owner: owner.clone(),
                    field: "model_driver_overrides.target",
                    target: target.clone(),
                });
            }
        }
        for variant in catalog
            .document
            .variants
            .iter()
            .chain(catalog.document.model_variants.values().flatten())
        {
            require_model_driver(
                model_drivers,
                owner,
                "variants.model_driver",
                &variant.model_driver,
            )?;
        }
    }
    for catalog in known_providers.values() {
        for provider in &catalog.providers {
            if let Some(rules_id) = &provider.provider_rules_id {
                let rules = provider_rules.get(rules_id).ok_or_else(|| {
                    CatalogBuildError::UnknownReference {
                        owner: catalog.catalog_id.clone(),
                        field: "providers.provider_rules_id",
                        target: rules_id.clone(),
                    }
                })?;
                if rules.document.provider_profile_id != provider.provider_profile_id {
                    return Err(CatalogBuildError::ReferenceMismatch {
                        owner: catalog.catalog_id.clone(),
                        field: "providers.provider_rules_id",
                        target: rules_id.clone(),
                        expected: provider.provider_profile_id.clone(),
                    });
                }
            }
        }
    }
    Ok(())
}

fn require_model_driver(
    model_drivers: &BTreeMap<String, CompiledModelDriverCatalog>,
    owner: &str,
    field: &'static str,
    target: &str,
) -> Result<(), CatalogBuildError> {
    if model_drivers.contains_key(target) {
        Ok(())
    } else {
        Err(CatalogBuildError::UnknownReference {
            owner: owner.to_owned(),
            field,
            target: target.to_owned(),
        })
    }
}

fn validate_nonempty_strings<'a>(
    kind: CatalogKind,
    owner: &str,
    field: &'static str,
    values: impl IntoIterator<Item = &'a str>,
) -> Result<(), CatalogBuildError> {
    for value in values {
        validate_nonempty_field(kind, owner, field, value)?;
    }
    Ok(())
}

fn validate_unique_nonempty<'a>(
    kind: CatalogKind,
    owner: &str,
    field: &'static str,
    values: impl IntoIterator<Item = &'a str>,
) -> Result<(), CatalogBuildError> {
    let mut seen = BTreeSet::new();
    for value in values {
        validate_nonempty_field(kind, owner, field, value)?;
        if !seen.insert(value) {
            return Err(CatalogBuildError::InvalidValue {
                owner: owner.to_owned(),
                field,
                reason: format!("duplicate value {value:?}"),
            });
        }
    }
    Ok(())
}

fn validate_nonempty_field(
    _kind: CatalogKind,
    owner: &str,
    field: &'static str,
    value: &str,
) -> Result<(), CatalogBuildError> {
    if value.trim().is_empty() {
        Err(CatalogBuildError::InvalidValue {
            owner: owner.to_owned(),
            field,
            reason: "must be non-empty".to_owned(),
        })
    } else {
        Ok(())
    }
}

fn valid_json_pointer(value: &str) -> bool {
    value.starts_with('/')
        && value.bytes().enumerate().all(|(position, byte)| {
            byte != b'~' || matches!(value.as_bytes().get(position + 1), Some(b'0' | b'1'))
        })
}
