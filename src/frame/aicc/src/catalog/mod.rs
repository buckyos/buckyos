#[macro_use]
mod schema;
mod validation;
mod pricing;
mod logical_tree;

pub(crate) use logical_tree::{validate_logical_tree, DEFAULT_LOGICAL_TREE};

pub(crate) use schema::{
    family_segment, CatalogBuildOptions, CatalogDocuments, CatalogKind, CurrentCatalogFile,
    KnownProvider, KnownProviderCatalog, LlmModel, LogicalTask, LogicalTreeCatalog, LogicalTreeNode, LogicalTreeOverlay, ModelDriverCatalog, ModelIdentity,
    ModelMatchFailure, ModelSemantics, ModelStability, Pricing, PricingAddon, PricingBasisEntry,
    PricingBasisRef, RelativePricing,
    PricingRule, PricingTierStep, PricingTiers, PricingTimeWindow, PricingUnit, PricingWeekday,
    ProviderCredentialDescriptor, ProviderCredentialKind, ProviderExactRule, ProviderFieldMode,
    ProviderFieldSchema, ProviderModelAccess, ProviderModelMatch, ProviderPatternRule,
    ProviderPricingCatalog, ProviderRuleAction, ProviderRulesCatalog, ProviderVariantRule, RequestRule,
    ResolvedModelSemantics, ResolvedProviderConfiguration, ResolvedProviderRule, TierDimension,
    TierMode, REPORTED_COST_HOST_PLACEHOLDER,
};
pub(crate) use schema::Effort;
#[cfg(test)]
pub(crate) use schema::ProviderRuleMatchKind;
pub(crate) use validation::validate_pricing;
#[cfg(test)]
pub(crate) use pricing::{
    preinstalled_catalog, pricing_from_relative, pulled_catalog, pulled_pricing_files,
};
use validation::{
    llm_pattern_ids, validate_known_provider_catalog, validate_model_driver,
    validate_provider_rules, validate_references, validate_segment,
};

use crate::error::{CatalogBuildError, CatalogResolveError, MatchCompileError};
use crate::matching::{
    CompiledMatchRule, CompiledRuleSet, MatchContext, MatchRule, RuleEntry,
    PROVIDER_RULE_MATCH_SCHEMA, REQUEST_RULE_MATCH_SCHEMA,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt;

const MODEL_DRIVER_FORMAT: &str = "buckyos.aicc.model-driver-catalog";
const PROVIDER_RULES_FORMAT: &str = "buckyos.aicc.provider-rules-catalog";
const KNOWN_PROVIDER_FORMAT: &str = "buckyos.aicc.known-provider-catalog";
const PROVIDER_PRICING_FORMAT: &str = "buckyos.aicc.provider-pricing-catalog";
const LOGICAL_TREE_FORMAT: &str = "buckyos.aicc.logical-tree-catalog";
const MODEL_DRIVER_SCHEMA_VERSION: u32 = 2;
const PROVIDER_RULES_SCHEMA_VERSION: u32 = 1;
const KNOWN_PROVIDER_SCHEMA_VERSION: u32 = 1;
const MODEL_DRIVER_SUPPORTED_SCHEMA_REVISION: u32 = 2;
const PROVIDER_RULES_SUPPORTED_SCHEMA_REVISION: u32 = 3;
const KNOWN_PROVIDER_SUPPORTED_SCHEMA_REVISION: u32 = 4;

#[derive(Clone, Debug)]
struct CompiledModelDriverCatalog {
    document: ModelDriverCatalog,
    exact_index: BTreeMap<String, usize>,
    llm_models: BTreeMap<String, LlmModel>,
    relative_pricing: BTreeMap<String, usize>,
}

#[derive(Clone, Debug)]
struct CompiledProviderRule {
    request_conditions: Vec<Option<CompiledMatchRule>>,
}

#[derive(Clone, Debug)]
struct CompiledProviderRulesCatalog {
    document: ProviderRulesCatalog,
    exact_index: BTreeMap<String, usize>,
    patterns: CompiledRuleSet,
    exact_compiled: Vec<CompiledProviderRule>,
    pattern_compiled: Vec<CompiledProviderRule>,
    compiled_access_rules: Vec<CompiledMatchRule>,
    compiled_variants: Vec<CompiledMatchRule>,
    compiled_model_variants: BTreeMap<String, Vec<CompiledMatchRule>>,
}

#[derive(Clone, Debug)]
pub(crate) struct CatalogSnapshot {
    target_revision_seq: u64,
    model_drivers: BTreeMap<String, CompiledModelDriverCatalog>,
    provider_rules: BTreeMap<String, CompiledProviderRulesCatalog>,
    known_provider_catalogs: BTreeMap<String, KnownProviderCatalog>,
    provider_pricing: BTreeMap<String, pricing::CompiledProviderPricing>,
    logical_trees: BTreeMap<String, LogicalTreeCatalog>,
    model_exact_index: BTreeMap<String, Vec<String>>,
    known_provider_index: BTreeMap<String, (String, usize)>,
    provenance: BTreeMap<(CatalogKind, String), CatalogItemProvenance>,
}

/// The `schema_version` this binary reads for a catalog kind.
pub(crate) fn supported_schema_version(kind: CatalogKind) -> u32 {
    match kind {
        CatalogKind::ModelDriver => MODEL_DRIVER_SCHEMA_VERSION,
        CatalogKind::ProviderRules => PROVIDER_RULES_SCHEMA_VERSION,
        CatalogKind::ProviderPricing => pricing::PROVIDER_PRICING_SCHEMA_VERSION,
        CatalogKind::KnownProvider => KNOWN_PROVIDER_SCHEMA_VERSION,
        CatalogKind::LogicalTree => logical_tree::LOGICAL_TREE_SCHEMA_VERSION,
    }
}

impl CatalogKind {
    pub(crate) const ALL: [CatalogKind; 5] = [
        CatalogKind::ModelDriver,
        CatalogKind::ProviderRules,
        CatalogKind::ProviderPricing,
        CatalogKind::KnownProvider,
        CatalogKind::LogicalTree,
    ];

    /// The kind named by a `config_feed` item header.
    pub(crate) fn from_feed_kind(kind: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|candidate| candidate.to_string() == kind)
    }
}

/// Where an item of the effective configuration came from (`config_feed`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CatalogItemProvenance {
    pub iat: u64,
    pub obj_id: String,
    pub origin: config_feed::ItemOrigin,
}

impl CatalogSnapshot {
    pub(crate) fn from_current_files(
        target_revision_seq: u64,
        files: impl IntoIterator<Item = CurrentCatalogFile>,
        options: &CatalogBuildOptions,
    ) -> Result<Self, CatalogBuildError> {
        let mut documents = CatalogDocuments::default();
        for (position, file) in files.into_iter().enumerate() {
            match file.kind {
                CatalogKind::ModelDriver => {
                    documents
                        .model_drivers
                        .push(serde_json::from_slice(&file.contents).map_err(|source| {
                            CatalogBuildError::InvalidJson {
                                kind: file.kind,
                                position,
                                source,
                            }
                        })?)
                }
                CatalogKind::ProviderRules => {
                    documents
                        .provider_rules
                        .push(serde_json::from_slice(&file.contents).map_err(|source| {
                            CatalogBuildError::InvalidJson {
                                kind: file.kind,
                                position,
                                source,
                            }
                        })?)
                }
                CatalogKind::ProviderPricing => {
                    documents
                        .provider_pricing
                        .push(serde_json::from_slice(&file.contents).map_err(|source| {
                            CatalogBuildError::InvalidJson {
                                kind: file.kind,
                                position,
                                source,
                            }
                        })?)
                }
                CatalogKind::KnownProvider => {
                    documents
                        .known_providers
                        .push(serde_json::from_slice(&file.contents).map_err(|source| {
                            CatalogBuildError::InvalidJson {
                                kind: file.kind,
                                position,
                                source,
                            }
                        })?)
                }
                CatalogKind::LogicalTree => {
                    documents
                        .logical_trees
                        .push(serde_json::from_slice(&file.contents).map_err(|source| {
                            CatalogBuildError::InvalidJson {
                                kind: file.kind,
                                position,
                                source,
                            }
                        })?)
                }
            }
        }
        Self::build(target_revision_seq, documents, options)
    }

    pub(crate) fn build(
        target_revision_seq: u64,
        documents: CatalogDocuments,
        options: &CatalogBuildOptions,
    ) -> Result<Self, CatalogBuildError> {
        let mut model_drivers = BTreeMap::new();
        for document in documents.model_drivers {
            validate_model_driver(&document, options)?;
            let id = document.model_driver_id.clone();
            let compiled = compile_model_driver(document)?;
            if model_drivers.insert(id.clone(), compiled).is_some() {
                return Err(CatalogBuildError::DuplicateCatalog {
                    kind: CatalogKind::ModelDriver,
                    id,
                });
            }
        }

        let mut names = BTreeMap::new();
        for (driver, catalog) in &model_drivers {
            for (path, owner) in catalog
                .document
                .specs
                .iter()
                .map(|spec| {
                    (
                        format!("llm.{}", spec.id),
                        format!("{driver} spec {}", spec.id),
                    )
                })
                .chain(
                    catalog
                        .llm_models
                        .iter()
                        .map(|(id, model)| (model.family.clone(), format!("{driver} model {id}"))),
                )
            {
                if let Some(previous) = names.insert(path.clone(), owner.clone()) {
                    return Err(CatalogBuildError::InvalidValue {
                        owner,
                        field: "llm.family_id/specs.id",
                        reason: format!("{path} conflicts with {previous}"),
                    });
                }
            }
        }

        let mut provider_rules = BTreeMap::new();
        for document in documents.provider_rules {
            validate_provider_rules(&document)?;
            let id = document.provider_profile_id.clone();
            let compiled = compile_provider_rules(document)?;
            if provider_rules.insert(id.clone(), compiled).is_some() {
                return Err(CatalogBuildError::DuplicateCatalog {
                    kind: CatalogKind::ProviderRules,
                    id,
                });
            }
        }

        let mut known_provider_catalogs = BTreeMap::new();
        for document in documents.known_providers {
            validate_known_provider_catalog(&document)?;
            let id = document.catalog_id.clone();
            if known_provider_catalogs
                .insert(id.clone(), document)
                .is_some()
            {
                return Err(CatalogBuildError::DuplicateCatalog {
                    kind: CatalogKind::KnownProvider,
                    id,
                });
            }
        }

        let mut provider_pricing = BTreeMap::new();
        for document in documents.provider_pricing {
            let id = document.provider_profile_id.clone();
            let compiled = pricing::compile_provider_pricing(document, &model_drivers)?;
            if provider_pricing.insert(id.clone(), compiled).is_some() {
                return Err(CatalogBuildError::DuplicateCatalog {
                    kind: CatalogKind::ProviderPricing,
                    id,
                });
            }
        }

        let mut logical_trees = BTreeMap::new();
        for document in documents.logical_trees {
            validate_logical_tree(&document)?;
            logical_tree::validate_logical_tree_names(&document, &model_drivers)?;
            let id = document.catalog_id.clone();
            if logical_trees.insert(id.clone(), document).is_some() {
                return Err(CatalogBuildError::DuplicateCatalog {
                    kind: CatalogKind::LogicalTree,
                    id,
                });
            }
        }

        validate_references(&model_drivers, &provider_rules, &known_provider_catalogs)?;

        let mut model_exact_index: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (driver_id, catalog) in &model_drivers {
            for model_id in catalog.exact_index.keys() {
                model_exact_index
                    .entry(model_id.clone())
                    .or_default()
                    .push(driver_id.clone());
            }
        }

        let mut known_provider_index = BTreeMap::new();
        for (catalog_id, catalog) in &known_provider_catalogs {
            for (position, provider) in catalog.providers.iter().enumerate() {
                if known_provider_index
                    .insert(
                        provider.provider_profile_id.clone(),
                        (catalog_id.clone(), position),
                    )
                    .is_some()
                {
                    return Err(CatalogBuildError::DuplicateKnownProvider {
                        provider_profile_id: provider.provider_profile_id.clone(),
                    });
                }
            }
        }

        Ok(Self {
            target_revision_seq,
            model_drivers,
            provider_rules,
            known_provider_catalogs,
            provider_pricing,
            logical_trees,
            model_exact_index,
            known_provider_index,
            provenance: BTreeMap::new(),
        })
    }

    pub(crate) fn with_provenance(
        mut self,
        provenance: BTreeMap<(CatalogKind, String), CatalogItemProvenance>,
    ) -> Self {
        self.provenance = provenance;
        self
    }

    pub(crate) fn provenance(&self, kind: CatalogKind, id: &str) -> Option<&CatalogItemProvenance> {
        self.provenance.get(&(kind, id.to_owned()))
    }

    pub(crate) fn provenances(&self) -> &BTreeMap<(CatalogKind, String), CatalogItemProvenance> {
        &self.provenance
    }

    /// The `iat` of an item; `None` for catalogs built without `config_feed`.
    pub(crate) fn item_iat(&self, kind: CatalogKind, id: &str) -> Option<u64> {
        self.provenance(kind, id).map(|provenance| provenance.iat)
    }

    /// Identifies everything provider inventories are built from: every
    /// item except the logical tree. `None` without provenance.
    pub(crate) fn inventory_fingerprint(&self) -> Option<String> {
        if self.provenance.is_empty() {
            return None;
        }
        let mut digest = <sha2::Sha256 as sha2::Digest>::new();
        for ((kind, id), provenance) in &self.provenance {
            if *kind == CatalogKind::LogicalTree {
                continue;
            }
            sha2::Digest::update(&mut digest, format!("{kind}\n{id}\n{}\n", provenance.obj_id));
        }
        Some(hex::encode(sha2::Digest::finalize(digest)))
    }

    pub(crate) fn target_revision_seq(&self) -> u64 {
        self.target_revision_seq
    }

    pub(crate) fn provider_pricing(&self, provider_profile_id: &str) -> Option<&ProviderPricingCatalog> {
        self.provider_pricing
            .get(provider_profile_id)
            .map(|catalog| &catalog.document)
    }

    pub(crate) fn logical_tree(&self, catalog_id: &str) -> Option<&LogicalTreeCatalog> {
        self.logical_trees.get(catalog_id)
    }

    /// The task nodes of the default logical tree, `None` without one.
    pub(crate) fn logical_tasks(&self) -> Option<&[LogicalTask]> {
        self.logical_tree(DEFAULT_LOGICAL_TREE)
            .map(|tree| tree.tasks.as_slice())
    }

    /// The factory overlay of the default logical tree, `None` without one.
    pub(crate) fn logical_overlay(&self) -> Option<&LogicalTreeOverlay> {
        self.logical_tree(DEFAULT_LOGICAL_TREE)
            .map(|tree| &tree.overlay)
    }

    pub(crate) fn model_driver(&self, id: &str) -> Option<&ModelDriverCatalog> {
        self.model_drivers.get(id).map(|catalog| &catalog.document)
    }

    /// The protocol family of the model maker's own API, when the Model
    /// Driver names one.
    pub(crate) fn model_protocol_family(&self, model_driver_id: &str) -> Option<&str> {
        self.model_driver(model_driver_id)?
            .protocol_family_id
            .as_deref()
    }

    pub(crate) fn model_drivers(&self) -> impl Iterator<Item = &ModelDriverCatalog> {
        self.model_drivers.values().map(|catalog| &catalog.document)
    }

    /// AICC's own guard on one call's input bytes when the settings name
    /// none: ten times the largest input ceiling a loaded model states
    /// (`*.max_input_bytes`), each taken as no more than `sendable` (what
    /// AICC's protocol clients carry in one request), and never under ten
    /// times the 64 MiB a call took before ceilings followed the model.
    pub(crate) fn default_resource_guard_bytes(&self, sendable: u64) -> u64 {
        const FLOOR: u64 = 10 * 64 * 1024 * 1024;
        let largest = self
            .model_drivers()
            .flat_map(|catalog| {
                catalog
                    .models
                    .iter()
                    .filter_map(|rule| rule.capabilities.as_ref())
                    .chain(
                        catalog
                            .patterns
                            .iter()
                            .filter_map(|rule| rule.capabilities.as_ref()),
                    )
                    .chain(catalog.defaults.capabilities.as_ref())
            })
            .flat_map(|capabilities| {
                buckyos_api::media_fit::limit_keys::ALL
                    .iter()
                    .filter(|key| key.ends_with(".max_input_bytes"))
                    .filter_map(|key| capabilities.get(*key).and_then(Value::as_u64))
                    .map(move |limit| limit.min(sendable))
            })
            .max()
            .unwrap_or(0);
        largest.saturating_mul(10).max(FLOOR)
    }

    pub(crate) fn llm_model(&self, driver: &str, model: &str) -> Option<&LlmModel> {
        self.model_drivers.get(driver)?.llm_models.get(model)
    }

    pub(crate) fn llm_models(&self) -> impl Iterator<Item = (&str, &str, &LlmModel)> {
        self.model_drivers.iter().flat_map(|(driver, catalog)| {
            catalog
                .llm_models
                .iter()
                .map(move |(id, model)| (driver.as_str(), id.as_str(), model))
        })
    }

    pub(crate) fn instance_rules_id(name: &str) -> String {
        format!(
            "instance-{}",
            name.as_bytes()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        )
    }

    pub(crate) fn with_instance_catalog(
        &self,
        name: &str,
        value: &Value,
    ) -> Result<Self, CatalogBuildError> {
        let mut document: ProviderRulesCatalog =
            serde_json::from_value(value.clone()).map_err(|source| {
                CatalogBuildError::InvalidJson {
                    kind: CatalogKind::ProviderRules,
                    position: 0,
                    source,
                }
            })?;
        let id = Self::instance_rules_id(name);
        document.provider_profile_id = id.clone();
        validate_provider_rules(&document)?;
        let compiled = compile_provider_rules(document)?;
        let mut snapshot = self.clone();
        snapshot.provider_rules.insert(id, compiled);
        validate_references(
            &snapshot.model_drivers,
            &snapshot.provider_rules,
            &snapshot.known_provider_catalogs,
        )?;
        Ok(snapshot)
    }

    pub(crate) fn provider_rules(&self, id: &str) -> Option<&ProviderRulesCatalog> {
        self.provider_rules.get(id).map(|catalog| &catalog.document)
    }

    pub(crate) fn provider_model_identity_override(
        &self,
        provider_rules_id: &str,
        provider_model_id: &str,
    ) -> Option<Result<ModelIdentity, ModelMatchFailure>> {
        let target = self
            .provider_rules(provider_rules_id)?
            .model_driver_overrides
            .get(provider_model_id)?;
        Some(
            target
                .split_once('/')
                .filter(|(driver, model)| self.resolve_model(driver, model).is_ok())
                .map(|(driver, model)| ModelIdentity {
                    model_driver_id: driver.into(),
                    model_id: model.into(),
                })
                .ok_or_else(|| ModelMatchFailure::InvalidOverride {
                    target: target.clone(),
                }),
        )
    }

    /// Matches `<vendor>/<model>` through the rules' vendor prefixes: the exact
    /// model ID first, then a unique case-insensitive one.
    pub(crate) fn provider_vendor_prefixed_identity(
        &self,
        provider_rules_id: &str,
        provider_model_id: &str,
    ) -> Option<Result<ModelIdentity, ModelMatchFailure>> {
        let prefixes = self
            .provider_rules(provider_rules_id)?
            .model_driver_vendor_prefixes
            .as_ref()?;
        let (vendor, model) = provider_model_id.split_once('/')?;
        let vendor = vendor.to_ascii_lowercase();
        let driver = prefixes.get(&vendor).map_or(vendor.as_str(), String::as_str);
        if self.resolve_model(driver, model).is_ok() {
            return Some(Ok(ModelIdentity {
                model_driver_id: driver.into(),
                model_id: model.into(),
            }));
        }
        let matches = self
            .model_driver(driver)
            .into_iter()
            .flat_map(|catalog| &catalog.models)
            .filter(|entry| entry.id.eq_ignore_ascii_case(model))
            .map(|entry| ModelIdentity {
                model_driver_id: driver.into(),
                model_id: entry.id.clone(),
            })
            .collect::<Vec<_>>();
        Some(match matches.as_slice() {
            [identity] => Ok(identity.clone()),
            [] => Err(ModelMatchFailure::UnresolvedAlias),
            _ => Err(ModelMatchFailure::Ambiguous {
                candidates: matches,
            }),
        })
    }


    pub(crate) fn known_provider(&self, provider_profile_id: &str) -> Option<&KnownProvider> {
        let (catalog_id, position) = self.known_provider_index.get(provider_profile_id)?;
        self.known_provider_catalogs
            .get(catalog_id)
            .and_then(|catalog| catalog.providers.get(*position))
    }

    pub(crate) fn protocol_default_rules_id(
        &self,
        protocol_family_id: &str,
        protocol_adapter_id: &str,
    ) -> Option<&str> {
        self.known_provider(protocol_family_id)
            .filter(|provider| provider.protocol_adapter_id == protocol_adapter_id)
            .and_then(|provider| provider.provider_rules_id.as_deref())
            .filter(|id| self.provider_rules(id).is_some())
    }

    pub(crate) fn known_providers(&self) -> impl Iterator<Item = &KnownProvider> {
        self.known_provider_index
            .values()
            .filter_map(|(catalog_id, position)| {
                self.known_provider_catalogs
                    .get(catalog_id)
                    .and_then(|catalog| catalog.providers.get(*position))
            })
    }

    pub(crate) fn resolve_provider_configuration(
        &self,
        provider_profile_id: &str,
    ) -> Result<ResolvedProviderConfiguration, CatalogResolveError> {
        let provider = self.known_provider(provider_profile_id).ok_or_else(|| {
            CatalogResolveError::UnknownKnownProvider {
                provider_profile_id: provider_profile_id.to_owned(),
            }
        })?;
        let provider_rules_id = provider.provider_rules_id.as_ref().ok_or_else(|| {
            CatalogResolveError::MissingProviderRulesReference {
                provider_profile_id: provider_profile_id.to_owned(),
            }
        })?;
        let rules = self.provider_rules(provider_rules_id).ok_or_else(|| {
            CatalogResolveError::UnknownProviderRules {
                provider_profile_id: provider_rules_id.clone(),
            }
        })?;
        if rules.provider_profile_id != provider.provider_profile_id {
            return Err(CatalogResolveError::ProviderRulesIdentityMismatch {
                provider_profile_id: provider.provider_profile_id.clone(),
                provider_rules_id: provider_rules_id.clone(),
                rules_provider_profile_id: rules.provider_profile_id.clone(),
            });
        }
        Ok(ResolvedProviderConfiguration {
            provider_profile_id: provider.provider_profile_id.clone(),
            display_name: provider.display_name.clone(),
            default_base_url: provider.base_url.clone(),
            credential: provider.credential.clone(),
            credential_variants: provider.credential_variants.clone(),
            connection: provider.connection.clone(),
            protocol_adapter_id: provider.protocol_adapter_id.clone(),
            protocol_adapter_base_url: provider.protocol_adapter_base_url.clone(),
            extra_protocol_adapters: provider.extra_protocol_adapters.clone(),
            state_namespace: provider.state_namespace.clone(),
            discovery_behavior_id: provider.discovery_behavior_id.clone(),
            dynamic_login_behavior_id: provider.dynamic_login_behavior_id.clone(),
            connection_behavior_id: provider.connection_behavior_id.clone(),
            provider_rules_id: provider_rules_id.clone(),
        })
    }

    #[cfg(test)]
    pub(crate) fn matching_provider_variants(
        &self,
        provider_profile_id: &str,
        context: &MatchContext,
    ) -> Result<Vec<&ProviderVariantRule>, CatalogResolveError> {
        let catalog = self
            .provider_rules
            .get(provider_profile_id)
            .ok_or_else(|| CatalogResolveError::UnknownProviderRules {
                provider_profile_id: provider_profile_id.to_owned(),
            })?;
        Ok(catalog
            .document
            .variants
            .iter()
            .zip(&catalog.compiled_variants)
            .filter_map(|(variant, condition)| condition.matches(context).then_some(variant))
            .collect())
    }

    pub(crate) fn matching_provider_variants_for_model(
        &self,
        provider_profile_id: &str,
        context: &MatchContext,
    ) -> Result<Vec<&ProviderVariantRule>, CatalogResolveError> {
        let catalog = self
            .provider_rules
            .get(provider_profile_id)
            .ok_or_else(|| CatalogResolveError::UnknownProviderRules {
                provider_profile_id: provider_profile_id.to_owned(),
            })?;
        let override_id = context
            .get("provider_model_id")
            .and_then(Value::as_str)
            .filter(|id| catalog.document.model_variants.contains_key(*id));
        let (variants, compiled) = if let Some(id) = override_id {
            (
                &catalog.document.model_variants[id],
                &catalog.compiled_model_variants[id],
            )
        } else {
            (&catalog.document.variants, &catalog.compiled_variants)
        };
        Ok(variants
            .iter()
            .zip(compiled)
            .filter_map(|(variant, condition)| {
                let mut context = context.clone();
                context.insert("variant".into(), Value::String(variant.variant.clone()));
                condition.matches(&context).then_some(variant)
            })
            .collect())
    }

    pub(crate) fn executable_variants(
        &self,
        rules: &str,
        driver: &str,
        model: &str,
        context: &MatchContext,
    ) -> Result<Vec<&ProviderVariantRule>, CatalogResolveError> {
        if self.provider_rules(rules).is_none() {
            return Ok(Vec::new());
        }
        let llm = self.llm_model(driver, model);
        let matches = self
            .matching_provider_variants_for_model(rules, context)?
            .into_iter()
            .filter(|variant| variant.model_driver == driver)
            .filter(|variant| {
                llm.map_or(!variant.variant.starts_with("reasoning-"), |llm| {
                    llm.semantics
                        .supported_efforts
                        .iter()
                        .any(|effort| effort.variant().as_deref() == Some(&variant.variant))
                })
            })
            .collect::<Vec<_>>();
        Ok(matches
            .iter()
            .copied()
            .filter(|variant| {
                matches
                    .iter()
                    .filter(|other| other.variant == variant.variant)
                    .count()
                    == 1
            })
            .collect())
    }

    pub(crate) fn resolve_model(
        &self,
        driver: &str,
        model: &str,
    ) -> Result<ResolvedModelSemantics, CatalogResolveError> {
        let catalog = self.model_drivers.get(driver).ok_or_else(|| {
            CatalogResolveError::UnknownModelDriver {
                model_driver_id: driver.into(),
            }
        })?;
        let position =
            catalog
                .exact_index
                .get(model)
                .ok_or_else(|| CatalogResolveError::UnknownModel {
                    model_driver_id: driver.into(),
                    model_id: model.into(),
                })?;
        Ok(ResolvedModelSemantics {
            catalog_iat: self.item_iat(CatalogKind::ModelDriver, driver),
            semantics: catalog
                .document
                .defaults
                .overlay(&model_rule_semantics!(&catalog.document.models[*position])),
        })
    }

    pub(crate) fn match_model(
        &self,
        provider_model_id: &str,
    ) -> Result<ModelIdentity, ModelMatchFailure> {
        if let Some(drivers) = self.model_exact_index.get(provider_model_id) {
            return unique_identity(
                drivers
                    .iter()
                    .map(|driver| ModelIdentity {
                        model_driver_id: driver.clone(),
                        model_id: provider_model_id.into(),
                    })
                    .collect(),
            );
        }
        let input = provider_model_id.to_lowercase();
        let mut longest = 0;
        let mut matches = Vec::new();
        for (id, drivers) in &self.model_exact_index {
            let needle = id.to_lowercase();
            if needle.len() < longest
                || !input.match_indices(&needle).any(|(start, _)| {
                    (start == 0
                        || !input[..start]
                            .chars()
                            .next_back()
                            .is_some_and(char::is_alphanumeric))
                        && snapshot_suffix(&input[start + needle.len()..])
                })
            {
                continue;
            }
            if needle.len() > longest {
                matches.clear();
                longest = needle.len();
            }
            matches.extend(drivers.iter().map(|driver| ModelIdentity {
                model_driver_id: driver.clone(),
                model_id: id.clone(),
            }));
        }
        unique_identity(matches)
    }

    #[cfg(test)]
    pub(crate) fn find_by_normalized_id(
        &self,
        normalized: &str,
        normalize: impl Fn(&str) -> String,
    ) -> Result<ModelIdentity, ModelMatchFailure> {
        unique_identity(
            self.model_exact_index
                .iter()
                .filter(|(id, _)| normalize(id) == normalized)
                .flat_map(|(id, drivers)| {
                    drivers.iter().map(move |driver| ModelIdentity {
                        model_driver_id: driver.clone(),
                        model_id: id.clone(),
                    })
                })
                .collect(),
        )
    }

    pub(crate) fn resolve_provider_rule(
        &self,
        provider_profile_id: &str,
        provider_model_id: &str,
        dimensions: &MatchContext,
    ) -> Result<Option<ResolvedProviderRule>, CatalogResolveError> {
        let catalog = self
            .provider_rules
            .get(provider_profile_id)
            .ok_or_else(|| CatalogResolveError::UnknownProviderRules {
                provider_profile_id: provider_profile_id.to_owned(),
            })?;
        if let Some(position) = catalog.exact_index.get(provider_model_id) {
            let rule = &catalog.document.models[*position];
            let action = provider_rule_action!(rule);
            let compiled = catalog.exact_compiled[*position].clone();
            return Ok(Some(ResolvedProviderRule {
                catalog_iat: self.item_iat(CatalogKind::ProviderRules, provider_profile_id),
                #[cfg(test)]
                match_kind: ProviderRuleMatchKind::Exact,
                #[cfg(test)]
                trace: None,
                action,
                compiled,
            }));
        }

        let mut context = dimensions.clone();
        context.insert(
            "provider_model_id".to_owned(),
            Value::String(provider_model_id.to_owned()),
        );
        let Some(trace) = catalog.patterns.first_match(&context) else {
            return Ok(None);
        };
        let position = trace.position;
        let rule = &catalog.document.patterns[position];
        let action = provider_rule_action!(rule);
        let compiled = catalog.pattern_compiled[position].clone();
        Ok(Some(ResolvedProviderRule {
            catalog_iat: self.item_iat(CatalogKind::ProviderRules, provider_profile_id),
            #[cfg(test)]
            match_kind: ProviderRuleMatchKind::Pattern,
            #[cfg(test)]
            trace: Some(trace),
            action,
            compiled,
        }))
    }

    pub(crate) fn resolve_provider_access(
        &self,
        provider_profile_id: &str,
        provider_model_id: &str,
        dimensions: &MatchContext,
    ) -> Result<ProviderModelAccess, CatalogResolveError> {
        let catalog = self
            .provider_rules
            .get(provider_profile_id)
            .ok_or_else(|| CatalogResolveError::UnknownProviderRules {
                provider_profile_id: provider_profile_id.to_owned(),
            })?;
        let mut context = dimensions.clone();
        context.insert(
            "provider_model_id".to_owned(),
            Value::String(provider_model_id.to_owned()),
        );
        Ok(catalog
            .compiled_access_rules
            .iter()
            .zip(&catalog.document.access_rules)
            .find_map(|(compiled, rule)| compiled.matches(&context).then_some(rule.access))
            .unwrap_or_default())
    }
}

fn unique_identity(mut candidates: Vec<ModelIdentity>) -> Result<ModelIdentity, ModelMatchFailure> {
    candidates.sort();
    candidates.dedup();
    match candidates.len() {
        0 => Err(ModelMatchFailure::NoMatch),
        1 => Ok(candidates.remove(0)),
        _ => Err(ModelMatchFailure::Ambiguous { candidates }),
    }
}

fn snapshot_suffix(suffix: &str) -> bool {
    if suffix.is_empty() {
        return true;
    }
    let Some(date) = suffix.strip_prefix('-') else {
        return false;
    };
    match date.len() {
        4 | 6 | 8 => date.bytes().all(|c| c.is_ascii_digit()),
        10 => date.bytes().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                c == b'-'
            } else {
                c.is_ascii_digit()
            }
        }),
        _ => false,
    }
}

fn compile_model_driver(
    mut document: ModelDriverCatalog,
) -> Result<CompiledModelDriverCatalog, CatalogBuildError> {
    for rule in std::mem::take(&mut document.patterns) {
        for id in llm_pattern_ids(&document.model_driver_id, &rule.match_rule)? {
            if document.models.iter().any(|model| model.id == id) {
                continue;
            }
            let mut value = serde_json::to_value(&rule).expect("model rule serializes");
            value.as_object_mut().unwrap().remove("match");
            value["id"] = Value::String(id);
            document
                .models
                .push(serde_json::from_value(value).expect("exact model rule"));
        }
    }
    let mut exact_index = BTreeMap::new();
    for (position, rule) in document.models.iter().enumerate() {
        if exact_index.insert(rule.id.clone(), position).is_some() {
            return Err(CatalogBuildError::DuplicateExactRule {
                kind: CatalogKind::ModelDriver,
                catalog_id: document.model_driver_id.clone(),
                model_id: rule.id.clone(),
            });
        }
    }
    let mut llm_models = BTreeMap::new();
    for (id, position) in &exact_index {
        let rule = model_rule_semantics!(&document.models[*position]);
        let semantics = document.defaults.overlay(&rule);
        if semantics.exclude == Some(true) {
            continue;
        }
        if let Some(llm) = semantics.llm {
            let family = llm.family_id.clone().unwrap_or_else(|| family_segment(&id));
            validate_segment(
                &format!("{} model {id}", document.model_driver_id),
                "llm.family_id",
                &family,
            )?;
            llm_models.insert(
                id.clone(),
                LlmModel {
                    model_driver_id: document.model_driver_id.clone(),
                    origin_model_id: id.clone(),
                    family: format!("llm.{family}"),
                    semantics: llm,
                },
            );
        }
    }
    let relative_pricing = pricing::relative_pricing_index(&document, &exact_index)?;
    Ok(CompiledModelDriverCatalog {
        document,
        exact_index,
        llm_models,
        relative_pricing,
    })
}

fn compile_provider_rules(
    document: ProviderRulesCatalog,
) -> Result<CompiledProviderRulesCatalog, CatalogBuildError> {
    let mut exact_index = BTreeMap::new();
    for (position, rule) in document.models.iter().enumerate() {
        if exact_index.insert(rule.id.clone(), position).is_some() {
            return Err(CatalogBuildError::DuplicateExactRule {
                kind: CatalogKind::ProviderRules,
                catalog_id: document.provider_profile_id.clone(),
                model_id: rule.id.clone(),
            });
        }
    }
    let patterns = CompiledRuleSet::compile(
        document.patterns.iter().map(|rule| RuleEntry {
            rule_id: None,
            rule: rule.match_rule.clone(),
        }),
        &PROVIDER_RULE_MATCH_SCHEMA,
    )?;
    let exact_compiled = document
        .models
        .iter()
        .map(compile_provider_rule)
        .collect::<Result<Vec<_>, _>>()?;
    let pattern_compiled = document
        .patterns
        .iter()
        .map(compile_provider_rule)
        .collect::<Result<Vec<_>, _>>()?;
    let compiled_variants = document
        .variants
        .iter()
        .map(|variant| {
            CompiledMatchRule::compile(variant.match_rule.clone(), &PROVIDER_RULE_MATCH_SCHEMA)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let compiled_model_variants = document
        .model_variants
        .iter()
        .map(|(id, variants)| {
            let compiled = variants
                .iter()
                .map(|variant| {
                    CompiledMatchRule::compile(
                        variant.match_rule.clone(),
                        &PROVIDER_RULE_MATCH_SCHEMA,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok((id.clone(), compiled))
        })
        .collect::<Result<BTreeMap<_, _>, MatchCompileError>>()?;
    let compiled_access_rules = document
        .access_rules
        .iter()
        .map(|rule| {
            CompiledMatchRule::compile(rule.match_rule.clone(), &PROVIDER_RULE_MATCH_SCHEMA)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(CompiledProviderRulesCatalog {
        document,
        exact_index,
        patterns,
        exact_compiled,
        pattern_compiled,
        compiled_access_rules,
        compiled_variants,
        compiled_model_variants,
    })
}

trait ProviderRuleData {
    fn request_rules(&self) -> &[RequestRule];
}

impl ProviderRuleData for ProviderExactRule {
    fn request_rules(&self) -> &[RequestRule] {
        &self.request_rules
    }
}

impl ProviderRuleData for ProviderPatternRule {
    fn request_rules(&self) -> &[RequestRule] {
        &self.request_rules
    }
}

fn compile_provider_rule(
    rule: &impl ProviderRuleData,
) -> Result<CompiledProviderRule, MatchCompileError> {
    let request_conditions = rule
        .request_rules()
        .iter()
        .map(|rule| {
            rule.when
                .clone()
                .map(|condition| CompiledMatchRule::compile(condition, &REQUEST_RULE_MATCH_SCHEMA))
                .transpose()
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(CompiledProviderRule { request_conditions })
}

impl From<MatchCompileError> for CatalogBuildError {
    fn from(value: MatchCompileError) -> Self {
        Self::Match(value)
    }
}

impl fmt::Display for CatalogBuildError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidJson {
                kind,
                position,
                source,
            } => write!(
                formatter,
                "invalid {kind} catalog JSON at file position {position}: {source}"
            ),
            Self::InvalidFormat {
                kind,
                id,
                expected,
                actual,
            } => write!(
                formatter,
                "invalid {kind} catalog {id:?} format: expected {expected:?}, got {actual:?}"
            ),
            Self::UnsupportedSchema {
                kind,
                id,
                schema_version,
                schema_revision,
            } => write!(
                formatter,
                "unsupported {kind} catalog {id:?} schema {schema_version}.{schema_revision}"
            ),
            Self::UnsupportedFeature { owner, feature } => {
                write!(formatter, "catalog {owner:?} requires unsupported feature {feature:?}")
            }
            Self::DuplicateCatalog { kind, id } => {
                write!(formatter, "duplicate {kind} catalog identity {id:?}")
            }
            Self::DuplicateExactRule {
                kind,
                catalog_id,
                model_id,
            } => write!(
                formatter,
                "duplicate exact model {model_id:?} in {kind} catalog {catalog_id:?}"
            ),
            Self::DuplicateKnownProvider {
                provider_profile_id,
            } => write!(
                formatter,
                "duplicate known provider profile {provider_profile_id:?}"
            ),
            Self::UnknownReference {
                owner,
                field,
                target,
            } => write!(
                formatter,
                "catalog {owner:?} field {field} references unknown identity {target:?}"
            ),
            Self::ReferenceMismatch {
                owner,
                field,
                target,
                expected,
            } => write!(
                formatter,
                "catalog {owner:?} field {field} reference {target:?} does not belong to {expected:?}"
            ),
            Self::InvalidValue {
                owner,
                field,
                reason,
            } => write!(
                formatter,
                "catalog {owner:?} has invalid {field}: {reason}"
            ),
            Self::StaticDynamicBoundary { owner, field } => write!(
                formatter,
                "catalog {owner:?} contains dynamic discovery fact in static field {field}"
            ),
            Self::Match(source) => write!(formatter, "catalog match rule failed to compile: {source}"),
        }
    }
}

impl Error for CatalogBuildError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::InvalidJson { source, .. } => Some(source),
            Self::Match(source) => Some(source),
            _ => None,
        }
    }
}

impl fmt::Display for CatalogResolveError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownKnownProvider {
                provider_profile_id,
            } => write!(formatter, "unknown Known Provider {provider_profile_id:?}"),
            Self::MissingProviderRulesReference {
                provider_profile_id,
            } => write!(
                formatter,
                "Known Provider {provider_profile_id:?} has no Provider Rules reference"
            ),
            Self::ProviderRulesIdentityMismatch {
                provider_profile_id,
                provider_rules_id,
                rules_provider_profile_id,
            } => write!(
                formatter,
                "Known Provider {provider_profile_id:?} references Provider Rules {provider_rules_id:?} belonging to {rules_provider_profile_id:?}"
            ),
            Self::UnknownModelDriver { model_driver_id } => {
                write!(formatter, "unknown model driver {model_driver_id:?}")
            }
            Self::UnknownProviderRules {
                provider_profile_id,
            } => write!(
                formatter,
                "unknown Provider Rules catalog {provider_profile_id:?}"
            ),
            Self::UnknownModel { model_driver_id, model_id } => write!(formatter, "unknown model {model_driver_id}/{model_id}"),
        }
    }
}

impl Error for CatalogResolveError {}

#[cfg(test)]
mod tests;
