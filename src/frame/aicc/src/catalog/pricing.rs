//! Ratio prices: a Model Driver's relative pricing times a Provider's price
//! basis (design/aicc/provider_pricing_sources.md).

use super::*;

/// Relative token rates count per million tokens.
const TOKENS_PER_RELATIVE_UNIT: f64 = 1_000_000.0;
pub(super) const PROVIDER_PRICING_SCHEMA_VERSION: u32 = 1;
const CREDIT_CURRENCY: &str = "CREDIT";

/// The dimensions a price group's base may name.
const BASE_DIMENSIONS: &[&str] = &[
    "input_token",
    "output_token",
    "cache_input_token",
    "cache_write_input_token",
    "cache_write_1h_input_token",
    "audio_input_token",
    "image_input_token",
    "video_input_token",
    "audio_output_token",
    "image_output_token",
    "video_output_token",
    "amount",
];

#[derive(Clone, Debug)]
pub(super) struct CompiledProviderPricing {
    pub(super) document: ProviderPricingCatalog,
    base_urls: Vec<Vec<BaseUrlPattern>>,
}

/// One URL of `base_urls`: scheme, host labels (`*` is any one label),
/// port and path, compared after dropping a trailing `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct BaseUrlPattern {
    scheme: String,
    host: Vec<String>,
    port: Option<u16>,
    path: String,
}

impl BaseUrlPattern {
    fn parse(value: &str) -> Option<Self> {
        let url = reqwest::Url::parse(&value.replace("*.", "wildcard-label.")).ok()?;
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return None;
        }
        let host = url
            .host_str()?
            .split('.')
            .map(|label| if label == "wildcard-label" { "*" } else { label })
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if host.iter().skip(1).any(|label| label == "*") || value.contains('*') && host[0] != "*" {
            return None;
        }
        Some(Self {
            scheme: url.scheme().to_owned(),
            host,
            port: url.port(),
            path: url.path().trim_end_matches('/').to_owned(),
        })
    }

    fn matches(&self, endpoint: &str) -> bool {
        let Ok(url) = reqwest::Url::parse(endpoint) else {
            return false;
        };
        let Some(host) = url.host_str() else {
            return false;
        };
        let labels = host.trim_end_matches('.').split('.').collect::<Vec<_>>();
        url.scheme() == self.scheme
            && url.port() == self.port
            && url.path().trim_end_matches('/') == self.path
            && url.query().is_none()
            && labels.len() == self.host.len()
            && labels
                .iter()
                .zip(&self.host)
                .all(|(label, pattern)| pattern == "*" || label.eq_ignore_ascii_case(pattern))
    }
}

/// The ordinary `Pricing` of `relative` when 1.0 of its group costs `value`
/// in `currency`: token rates per token, unit amounts per unit, with tiers,
/// rules and add-ons scaled alike. The Credit price list calls it with
/// `CREDIT`.
pub(crate) fn pricing_from_relative(
    relative: &RelativePricing,
    value: f64,
    currency: &str,
) -> Pricing {
    let token = |rate: Option<f64>| rate.map(|rate| rate * value / TOKENS_PER_RELATIVE_UNIT);
    let unit = |amount: Option<f64>| amount.map(|amount| amount * value);
    Pricing {
        source_url: None,
        verified_at: None,
        ratio_exception: relative.ratio_exception.clone(),
        currency: currency.to_owned(),
        input_token: token(relative.input_token),
        output_token: token(relative.output_token),
        cache_input_token: token(relative.cache_input_token),
        cache_write_input_token: token(relative.cache_write_input_token),
        cache_write_1h_input_token: token(relative.cache_write_1h_input_token),
        audio_input_token: token(relative.audio_input_token),
        image_input_token: token(relative.image_input_token),
        video_input_token: token(relative.video_input_token),
        audio_output_token: token(relative.audio_output_token),
        image_output_token: token(relative.image_output_token),
        video_output_token: token(relative.video_output_token),
        estimated_cost: None,
        unit: relative.unit,
        amount: unit(relative.amount),
        rules: relative
            .rules
            .iter()
            .map(|rule| PricingRule {
                when: rule.when.clone(),
                amount: rule.amount * value,
                unit: rule.unit,
                input_token: token(rule.input_token),
                output_token: token(rule.output_token),
                cache_input_token: token(rule.cache_input_token),
                cache_write_input_token: token(rule.cache_write_input_token),
                cache_write_1h_input_token: token(rule.cache_write_1h_input_token),
                audio_input_token: token(rule.audio_input_token),
                image_input_token: token(rule.image_input_token),
                video_input_token: token(rule.video_input_token),
                audio_output_token: token(rule.audio_output_token),
                image_output_token: token(rule.image_output_token),
                video_output_token: token(rule.video_output_token),
            })
            .collect(),
        tiers: relative.tiers.as_ref().map(|tiers| PricingTiers {
            dimension: tiers.dimension,
            mode: tiers.mode,
            steps: tiers
                .steps
                .iter()
                .map(|step| PricingTierStep {
                    up_to: step.up_to,
                    input_token: token(step.input_token),
                    output_token: token(step.output_token),
                    cache_input_token: token(step.cache_input_token),
                    cache_write_input_token: token(step.cache_write_input_token),
                    cache_write_1h_input_token: token(step.cache_write_1h_input_token),
                    audio_input_token: token(step.audio_input_token),
                    image_input_token: token(step.image_input_token),
                    video_input_token: token(step.video_input_token),
                    audio_output_token: token(step.audio_output_token),
                    image_output_token: token(step.image_output_token),
                    video_output_token: token(step.video_output_token),
                    amount: unit(step.amount),
                    unit: step.unit,
                })
                .collect(),
        }),
        time_windows: Vec::new(),
        addons: relative
            .addons
            .iter()
            .map(|addon| PricingAddon {
                unit: addon.unit,
                amount: addon.amount * value,
            })
            .collect(),
    }
}

fn base_value(relative: &RelativePricing, dimension: &str) -> Option<f64> {
    match dimension {
        "input_token" => relative.input_token,
        "output_token" => relative.output_token,
        "cache_input_token" => relative.cache_input_token,
        "cache_write_input_token" => relative.cache_write_input_token,
        "cache_write_1h_input_token" => relative.cache_write_1h_input_token,
        "audio_input_token" => relative.audio_input_token,
        "image_input_token" => relative.image_input_token,
        "video_input_token" => relative.video_input_token,
        "audio_output_token" => relative.audio_output_token,
        "image_output_token" => relative.image_output_token,
        "video_output_token" => relative.video_output_token,
        "amount" => relative.amount,
        _ => None,
    }
}

fn valid_group_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' || ch == '_')
}

/// Validates the price groups and relative pricing of a Model Driver and
/// indexes the relative pricing by its exact model ID, which must exist
/// once `patterns` are expanded.
pub(super) fn relative_pricing_index(
    document: &ModelDriverCatalog,
    exact_index: &BTreeMap<String, usize>,
) -> Result<BTreeMap<String, usize>, CatalogBuildError> {
    let owner = &document.model_driver_id;
    let invalid = |field: &'static str, reason: String| CatalogBuildError::InvalidValue {
        owner: owner.clone(),
        field,
        reason,
    };
    let mut groups = BTreeMap::new();
    for group in &document.price_groups {
        if !valid_group_id(&group.id) {
            return Err(invalid(
                "price_groups.id",
                format!(
                    "`{}` must use lowercase letters, digits, `-` or `_`",
                    group.id
                ),
            ));
        }
        if !BASE_DIMENSIONS.contains(&group.base.dimension.as_str()) {
            return Err(invalid(
                "price_groups.base.dimension",
                format!("`{}` is not a price dimension", group.base.dimension),
            ));
        }
        if groups.insert(group.id.as_str(), group).is_some() {
            return Err(invalid(
                "price_groups.id",
                format!("duplicate price group `{}`", group.id),
            ));
        }
    }
    let mut index = BTreeMap::new();
    for (position, relative) in document.relative_pricing.iter().enumerate() {
        if !exact_index.contains_key(&relative.id) {
            return Err(CatalogBuildError::UnknownReference {
                owner: owner.clone(),
                field: "relative_pricing.id",
                target: relative.id.clone(),
            });
        }
        if !groups.contains_key(relative.group.as_str()) {
            return Err(CatalogBuildError::UnknownReference {
                owner: owner.clone(),
                field: "relative_pricing.group",
                target: relative.group.clone(),
            });
        }
        if index.insert(relative.id.clone(), position).is_some() {
            return Err(invalid(
                "relative_pricing.id",
                format!("duplicate relative pricing for `{}`", relative.id),
            ));
        }
        validate_pricing(
            &format!("{owner} relative pricing {}", relative.id),
            &pricing_from_relative(relative, 1.0, "RELATIVE"),
        )?;
    }
    for group in groups.values() {
        let base = index
            .get(&group.base.model)
            .map(|position| &document.relative_pricing[*position])
            .filter(|relative| relative.group == group.id);
        if base.and_then(|relative| base_value(relative, &group.base.dimension)) != Some(1.0) {
            return Err(invalid(
                "price_groups.base",
                format!(
                    "the {} of base model `{}` in group `{}` must be 1.0",
                    group.base.dimension, group.base.model, group.id
                ),
            ));
        }
    }
    Ok(index)
}

pub(super) fn compile_provider_pricing(
    document: ProviderPricingCatalog,
    model_drivers: &BTreeMap<String, CompiledModelDriverCatalog>,
) -> Result<CompiledProviderPricing, CatalogBuildError> {
    let owner = document.provider_profile_id.clone();
    if owner.trim().is_empty() {
        return Err(CatalogBuildError::InvalidValue {
            owner,
            field: "provider_profile_id",
            reason: "must be non-empty".into(),
        });
    }
    if document.format != PROVIDER_PRICING_FORMAT {
        return Err(CatalogBuildError::InvalidFormat {
            kind: CatalogKind::ProviderPricing,
            id: owner,
            expected: PROVIDER_PRICING_FORMAT,
            actual: document.format,
        });
    }
    if document.schema_version != PROVIDER_PRICING_SCHEMA_VERSION {
        return Err(CatalogBuildError::UnsupportedSchema {
            kind: CatalogKind::ProviderPricing,
            id: owner,
            schema_version: document.schema_version,
            schema_revision: 0,
        });
    }
    let invalid = |field: &'static str, reason: String| CatalogBuildError::InvalidValue {
        owner: owner.clone(),
        field,
        reason,
    };
    let mut base_urls = Vec::with_capacity(document.pricing_basis.len());
    for entry in &document.pricing_basis {
        let driver = model_drivers.get(&entry.model_driver).ok_or_else(|| {
            CatalogBuildError::UnknownReference {
                owner: owner.clone(),
                field: "pricing_basis.model_driver",
                target: entry.model_driver.clone(),
            }
        })?;
        if !driver
            .document
            .price_groups
            .iter()
            .any(|group| group.id == entry.group)
        {
            return Err(CatalogBuildError::UnknownReference {
                owner: owner.clone(),
                field: "pricing_basis.group",
                target: format!("{}/{}", entry.model_driver, entry.group),
            });
        }
        if entry.values.is_empty() {
            return Err(invalid(
                "pricing_basis.values",
                "a basis gives at least one currency".into(),
            ));
        }
        for (currency, value) in &entry.values {
            if currency.trim().eq_ignore_ascii_case(CREDIT_CURRENCY) {
                return Err(invalid(
                    "pricing_basis.values",
                    "CREDIT is the Zone's own unit, not a Provider cost currency".into(),
                ));
            }
            if currency.len() != 3 || !currency.bytes().all(|byte| byte.is_ascii_uppercase()) {
                return Err(invalid(
                    "pricing_basis.values",
                    format!("`{currency}` must be a three-letter uppercase currency"),
                ));
            }
            if !value.is_finite() || *value < 0.0 {
                return Err(invalid(
                    "pricing_basis.values",
                    format!("the {currency} value must be finite and non-negative"),
                ));
            }
        }
        if !entry.source_url.starts_with("https://") || entry.verified_at.trim().is_empty() {
            return Err(invalid(
                "pricing_basis.source_url/verified_at",
                "a basis names its official https price table and when it was checked".into(),
            ));
        }
        if entry.base_urls.is_empty() {
            return Err(invalid(
                "pricing_basis.base_urls",
                "a price is for the Provider URLs it names".into(),
            ));
        }
        base_urls.push(
            entry
                .base_urls
                .iter()
                .map(|url| {
                    BaseUrlPattern::parse(url).ok_or_else(|| {
                        invalid(
                            "pricing_basis.base_urls",
                            format!("`{url}` must be an https URL without credentials, query or fragment; `*` only as its first host label"),
                        )
                    })
                })
                .collect::<Result<Vec<_>, _>>()?,
        );
    }
    Ok(CompiledProviderPricing {
        document,
        base_urls,
    })
}

impl CatalogSnapshot {
    pub(crate) fn relative_pricing(&self, driver: &str, model: &str) -> Option<&RelativePricing> {
        let catalog = self.model_drivers.get(driver)?;
        catalog
            .relative_pricing
            .get(model)
            .map(|position| &catalog.document.relative_pricing[*position])
    }

    /// The ratio price of a model on an instance of `provider_profile_id`:
    /// its relative pricing times the first basis entry per currency whose
    /// `base_urls` cover every one of `endpoints` (the instance's base URL
    /// and its operation URLs). Several currencies need
    /// `settlement_currency`; any missing piece leaves the price unknown.
    pub(crate) fn basis_pricing(
        &self,
        provider_profile_id: &str,
        driver: &str,
        model: &str,
        endpoints: &[String],
        settlement_currency: Option<&str>,
    ) -> Option<(Pricing, PricingBasisRef)> {
        let relative = self.relative_pricing(driver, model)?;
        let catalog = self.provider_pricing.get(provider_profile_id)?;
        let mut matched: BTreeMap<&str, (&PricingBasisEntry, f64)> = BTreeMap::new();
        for (entry, patterns) in catalog
            .document
            .pricing_basis
            .iter()
            .zip(&catalog.base_urls)
        {
            if entry.model_driver != driver
                || entry.group != relative.group
                || endpoints.is_empty()
                || !endpoints.iter().all(|endpoint| {
                    patterns.iter().any(|pattern| pattern.matches(endpoint))
                })
            {
                continue;
            }
            for (currency, value) in &entry.values {
                matched.entry(currency.as_str()).or_insert((entry, *value));
            }
        }
        let (currency, (entry, value)) = match settlement_currency {
            Some(currency) => matched.remove_entry(currency)?,
            None if matched.len() == 1 => matched.pop_first()?,
            None => return None,
        };
        let mut pricing = pricing_from_relative(relative, value, currency);
        pricing.source_url = Some(entry.source_url.clone());
        pricing.verified_at = Some(entry.verified_at.clone());
        Some((
            pricing,
            PricingBasisRef {
                model_driver: entry.model_driver.clone(),
                group: entry.group.clone(),
                currency: currency.to_owned(),
                value,
                source_url: entry.source_url.clone(),
                verified_at: entry.verified_at.clone(),
            },
        ))
    }
}

/// Price items as a system that has pulled the subscription once holds
/// them: `driver_metadata/pricing/*.pricing.json`, which is never built in.
#[cfg(test)]
pub(crate) fn pulled_pricing_files() -> Vec<CurrentCatalogFile> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("driver_metadata/pricing");
    let mut paths = std::fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect::<Vec<_>>();
    paths.sort();
    paths
        .into_iter()
        .map(|path| CurrentCatalogFile {
            kind: CatalogKind::ProviderPricing,
            contents: std::fs::read(path).unwrap(),
        })
        .collect()
}

/// The built-in catalog alone, as a system holds it before its first pull.
#[cfg(test)]
pub(crate) fn preinstalled_catalog() -> std::sync::Arc<CatalogSnapshot> {
    catalog_with(Vec::new())
}

/// The built-in catalog plus the price items, as a system holds it after its
/// first pull.
#[cfg(test)]
pub(crate) fn pulled_catalog() -> std::sync::Arc<CatalogSnapshot> {
    catalog_with(pulled_pricing_files())
}

#[cfg(test)]
fn catalog_with(pulled: Vec<CurrentCatalogFile>) -> std::sync::Arc<CatalogSnapshot> {
    let files = crate::settings::load_builtin_metadata()
        .unwrap()
        .into_iter()
        .map(|file| CurrentCatalogFile {
            kind: file.kind,
            contents: file.contents,
        })
        .chain(pulled);
    std::sync::Arc::new(
        CatalogSnapshot::from_current_files(
            crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
            files,
            &CatalogBuildOptions::default(),
        )
        .unwrap(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn driver(relative: Value) -> Value {
        json!({
            "format": "buckyos.aicc.model-driver-catalog",
            "schema_version": 2,
            "schema_revision": 1,
            "model_driver_id": "vendor",
            "models": [
                {"id": "base", "api_types": ["embedding.text"]},
                {"id": "pro", "api_types": ["embedding.text"]},
                {"id": "draw", "api_types": ["image.txt2img"]}
            ],
            "price_groups": [
                {"id": "token", "base": {"model": "base", "dimension": "input_token"}},
                {"id": "image", "base": {"model": "draw", "dimension": "amount"}}
            ],
            "relative_pricing": relative
        })
    }

    fn relative() -> Value {
        json!([
            {"id": "base", "group": "token", "input_token": 1.0, "output_token": 4.0},
            {"id": "pro", "group": "token", "tiers": {"dimension": "input_tokens", "steps": [
                {"up_to": 1000, "input_token": 2.0, "output_token": 8.0},
                {"input_token": 4.0, "output_token": 16.0}
            ]}},
            {"id": "draw", "group": "image", "unit": "image", "amount": 1.0,
             "rules": [{"when": {"/resolution": "4K"}, "amount": 3.0}],
             "addons": [{"unit": "reference_image", "amount": 0.5}]}
        ])
    }

    fn basis(entries: Value) -> Value {
        json!({
            "format": "buckyos.aicc.provider-pricing-catalog",
            "schema_version": 1,
            "provider_profile_id": "vendor-direct",
            "pricing_basis": entries
        })
    }

    const API: &str = "https://api.vendor.example/v1";

    fn entry(group: &str, base_urls: Option<Value>, values: Value) -> Value {
        json!({
            "model_driver": "vendor",
            "group": group,
            "base_urls": base_urls.unwrap_or_else(|| json!([API])),
            "values": values,
            "source_url": "https://vendor.example/pricing",
            "verified_at": "2026-11-29"
        })
    }

    fn at(urls: &[&str]) -> Vec<String> {
        urls.iter().map(|url| url.to_string()).collect()
    }

    fn build(driver: Value, pricing: Option<Value>) -> Result<CatalogSnapshot, CatalogBuildError> {
        let mut files = vec![CurrentCatalogFile {
            kind: CatalogKind::ModelDriver,
            contents: serde_json::to_vec(&driver).unwrap(),
        }];
        files.extend(pricing.map(|pricing| CurrentCatalogFile {
            kind: CatalogKind::ProviderPricing,
            contents: serde_json::to_vec(&pricing).unwrap(),
        }));
        CatalogSnapshot::from_current_files(1, files, &CatalogBuildOptions::default())
    }

    #[test]
    fn ratio_price_scales_tokens_per_million_tiers_rules_and_add_ons() {
        let catalog = build(
            driver(relative()),
            Some(basis(json!([
                entry("token", None, json!({"USD": 0.5})),
                entry("image", None, json!({"USD": 0.02}))
            ]))),
        )
        .unwrap();
        let (base, reference) = catalog
            .basis_pricing(
                "vendor-direct",
                "vendor",
                "base",
                &at(&[API]),
                None,
            )
            .unwrap();
        assert_eq!(base.currency, "USD");
        assert_eq!(base.input_token, Some(0.5e-6));
        assert_eq!(base.output_token, Some(2e-6));
        assert_eq!(
            base.source_url.as_deref(),
            Some("https://vendor.example/pricing")
        );
        assert_eq!(
            (
                reference.group.as_str(),
                reference.currency.as_str(),
                reference.value
            ),
            ("token", "USD", 0.5)
        );
        let (pro, _) = catalog
            .basis_pricing(
                "vendor-direct",
                "vendor",
                "pro",
                &at(&[API]),
                None,
            )
            .unwrap();
        let steps = &pro.tiers.as_ref().unwrap().steps;
        assert_eq!(steps[0].up_to, Some(1000));
        assert_eq!(steps[0].input_token, Some(1e-6));
        assert_eq!(steps[1].output_token, Some(8e-6));
        let (draw, _) = catalog
            .basis_pricing(
                "vendor-direct",
                "vendor",
                "draw",
                &at(&[API]),
                None,
            )
            .unwrap();
        assert_eq!(draw.amount, Some(0.02));
        assert!((draw.rules[0].amount - 0.06).abs() < 1e-15);
        assert_eq!(draw.addons[0].amount, 0.01);
        assert!(draw.time_windows.is_empty());
        // The same function prices a Credit list from "1.0 = N Credit".
        let credit = pricing_from_relative(
            catalog.relative_pricing("vendor", "base").unwrap(),
            200.0,
            "CREDIT",
        );
        assert_eq!(credit.currency, "CREDIT");
        assert_eq!(credit.input_token, Some(200e-6));
    }

    #[test]
    fn a_price_needs_both_the_relative_price_and_a_basis() {
        let without_item = build(driver(relative()), None).unwrap();
        assert!(without_item
            .basis_pricing(
                "vendor-direct",
                "vendor",
                "base",
                &at(&[API]),
                None
            )
            .is_none());
        let catalog = build(
            driver(relative()),
            Some(basis(json!([entry("token", None, json!({"USD": 0.5}))]))),
        )
        .unwrap();
        // Another Provider of the same Model Driver has no basis of its own.
        assert!(catalog
            .basis_pricing("reseller", "vendor", "base", &at(&[API]), None)
            .is_none());
        // The image group has no basis on this Provider.
        assert!(catalog
            .basis_pricing(
                "vendor-direct",
                "vendor",
                "draw",
                &at(&[API]),
                None
            )
            .is_none());
    }

    #[test]
    fn several_currencies_need_the_settlement_currency() {
        let china = "https://api.vendor.cn/v1";
        let global = "https://api.vendor.example/v1";
        let dual = "https://dual.vendor.example/v1";
        let catalog = build(
            driver(relative()),
            Some(basis(json!([
                entry("token", Some(json!([china])), json!({"CNY": 1.0})),
                entry("token", Some(json!([global])), json!({"USD": 0.15})),
                entry("token", Some(json!([dual])), json!({"USD": 0.15, "CNY": 1.0})),
                entry("token", Some(json!([global, dual])), json!({"EUR": 0.5}))
            ]))),
        )
        .unwrap();
        let price = |url: &str, settlement: Option<&str>| {
            catalog
                .basis_pricing("vendor-direct", "vendor", "base", &at(&[url]), settlement)
                .map(|(pricing, _)| (pricing.currency, pricing.input_token))
        };
        assert_eq!(price(china, None), Some(("CNY".into(), Some(1e-6))));
        // `dual` gives USD, CNY and EUR, `global` USD and EUR: neither is chosen alone.
        assert_eq!(price(dual, None), None);
        assert_eq!(price(global, None), None);
        assert_eq!(price(dual, Some("CNY")), Some(("CNY".into(), Some(1e-6))));
        assert_eq!(price(global, Some("EUR")), Some(("EUR".into(), Some(0.5e-6))));
        // A settlement currency no basis gives leaves the price unknown.
        assert_eq!(price(china, Some("USD")), None);
    }

    #[test]
    fn a_price_belongs_to_the_provider_url() {
        let workspace = "https://*.eu.vendor.example/v1";
        let catalog = build(
            driver(relative()),
            Some(basis(json!([entry(
                "token",
                Some(json!([API, workspace, "https://api.vendor.example/media/"])),
                json!({"USD": 0.5})
            )]))),
        )
        .unwrap();
        let priced = |endpoints: &[&str]| {
            catalog
                .basis_pricing("vendor-direct", "vendor", "base", &at(endpoints), None)
                .is_some()
        };
        assert!(priced(&[API]));
        assert!(priced(&["https://API.vendor.example/v1/"]));
        assert!(priced(&["https://team-a.eu.vendor.example/v1"]));
        assert!(priced(&[API, "https://api.vendor.example/media"]));
        // The same Provider at another URL: a proxy, a plan path, another
        // port or scheme, a host the wildcard does not cover.
        assert!(!priced(&["https://proxy.example.com/v1"]));
        assert!(!priced(&["https://api.vendor.example/plan/v1"]));
        assert!(!priced(&["https://api.vendor.example:8443/v1"]));
        assert!(!priced(&["http://api.vendor.example/v1"]));
        assert!(!priced(&["https://a.b.eu.vendor.example/v1"]));
        assert!(!priced(&["https://api.vendor.example/v1?key=1"]));
        // Every endpoint of the instance must be one the price names.
        assert!(!priced(&[API, "https://proxy.example.com/media"]));
        assert!(!priced(&[]));
    }

    #[test]
    fn invalid_price_items_and_relative_pricing_are_rejected() {
        let rejected = |pricing: Value| build(driver(relative()), Some(pricing)).is_err();
        assert!(rejected(basis(json!([entry(
            "token",
            None,
            json!({"CREDIT": 1.0})
        )]))));
        assert!(rejected(basis(json!([entry(
            "token",
            None,
            json!({"usd": 1.0})
        )]))));
        assert!(rejected(basis(json!([entry("token", None, json!({}))]))));
        assert!(rejected(basis(json!([entry(
            "token",
            None,
            json!({"USD": -1.0})
        )]))));
        assert!(rejected(basis(json!([entry(
            "missing",
            None,
            json!({"USD": 1.0})
        )]))));
        let mut matched = basis(json!([entry("token", None, json!({"USD": 1.0}))]));
        matched["pricing_basis"][0]["match"] = json!({"region": "china"});
        assert!(rejected(matched));
        for urls in [
            json!([]),
            json!(["http://api.vendor.example/v1"]),
            json!(["https://user:secret@api.vendor.example/v1"]),
            json!(["https://api.*.vendor.example/v1"]),
            json!(["https://api.vendor.example/*"]),
            json!(["not a url"]),
        ] {
            assert!(
                rejected(basis(json!([entry("token", Some(urls.clone()), json!({"USD": 1.0}))]))),
                "{urls}"
            );
        }
        let mut absolute = basis(json!([entry("token", None, json!({"USD": 1.0}))]));
        absolute["pricing_basis"][0]["source_url"] = json!("http://vendor.example");
        assert!(rejected(absolute));
        let mut revision = basis(json!([]));
        revision["revision_seq"] = json!(1);
        assert!(rejected(revision));

        let invalid = |relative: Value| build(driver(relative), None).is_err();
        let mut base_not_one = relative();
        base_not_one[0]["input_token"] = json!(2.0);
        assert!(invalid(base_not_one));
        let mut unknown_model = relative();
        unknown_model[1]["id"] = json!("pro-*");
        assert!(invalid(unknown_model));
        let mut windows = relative();
        windows[0]["time_windows"] = json!([{"from": "09:00", "to": "12:00", "input_token": 2.0}]);
        assert!(invalid(windows));
        let mut currency = relative();
        currency[0]["currency"] = json!("USD");
        assert!(invalid(currency));
        let mut duplicate = relative();
        duplicate
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "base", "group": "token", "input_token": 1.0}));
        assert!(invalid(duplicate));
        let mut mixed = relative();
        mixed[0]["unit"] = json!("request");
        mixed[0]["amount"] = json!(1.0);
        assert!(invalid(mixed));
        let mut no_group = driver(relative());
        no_group["price_groups"] = json!([]);
        assert!(build(no_group, None).is_err());
    }

    #[test]
    fn relative_pricing_never_adds_an_exact_rule() {
        let mut value = driver(relative());
        value["models"] = json!([{"id": "draw", "api_types": ["image.txt2img"]}]);
        value["patterns"] = json!([{"match": {"origin_model_id": ["base", "pro"]}, "api_types": ["embedding.text"]}]);
        let catalog = build(value, None).unwrap();
        assert!(catalog.relative_pricing("vendor", "pro").is_some());
        let document = catalog.model_driver("vendor").unwrap();
        // The patterns were expanded, not shadowed by an exact entry per price.
        assert_eq!(document.models.len(), 3);
        assert!(catalog.resolve_model("vendor", "pro").is_ok());
    }
}
