use super::super::{
    validate_discovery, ProviderDiscovery, ProviderDiscoverySnapshot, ProviderResult,
};
#[cfg(test)]
use super::super::{
    CatalogOnlyDiscovery, DiscoveryMode, ProviderConnectionContract, ProviderProfile,
};
#[cfg(test)]
use crate::catalog::{CatalogKind, CurrentCatalogFile, ProviderRulesCatalog};
#[cfg(test)]
use crate::protocol::{CredentialKind, FAL_QUEUE_ADAPTER_ID};
use std::sync::Arc;

#[cfg(test)]
pub(crate) const FAL_PROVIDER_PROFILE_ID: &str = "fal";

#[cfg(test)]
pub(crate) fn fal_profile() -> ProviderProfile {
    super::builtin_profile(FAL_PROVIDER_PROFILE_ID, DiscoveryMode::CatalogOnly)
}

#[cfg(test)]
pub(crate) fn fal_known_provider() -> crate::catalog::KnownProvider {
    super::builtin_known_provider(FAL_PROVIDER_PROFILE_ID)
}

#[cfg(test)]
pub(crate) fn fal_connection_contract() -> ProviderConnectionContract {
    super::builtin_connection_contract(FAL_PROVIDER_PROFILE_ID)
}

#[cfg(test)]
pub(crate) fn fal_provider_rules(_revision_seq: u64) -> ProviderRulesCatalog {
    super::builtin_provider_rules(FAL_PROVIDER_PROFILE_ID)
}

#[cfg(test)]
pub(crate) fn fal_catalog_files() -> Vec<CurrentCatalogFile> {
    super::builtin_catalog_files(&[FAL_PROVIDER_PROFILE_ID])
}

#[cfg(test)]
pub(crate) fn fal_discovery(
    configured_inventory: ProviderDiscoverySnapshot,
) -> ProviderResult<Arc<dyn ProviderDiscovery>> {
    validate_discovery(&configured_inventory)?;
    Ok(Arc::new(CatalogOnlyDiscovery::new(configured_inventory)))
}

pub(crate) struct FalPricingDiscovery {
    pub inventory: Arc<dyn ProviderDiscovery>,
    pub transport: Arc<dyn super::openai_responses_compatible::OpenAiCompatibleModelsTransport>,
}

#[async_trait::async_trait]
impl ProviderDiscovery for FalPricingDiscovery {
    async fn refresh_catalog(
        &self,
        catalog: &crate::catalog::CatalogSnapshot,
        profile: &str,
    ) -> ProviderResult<()> {
        self.inventory.refresh_catalog(catalog, profile).await
    }

    async fn discover(
        &self,
        context: &super::super::DiscoveryContext<'_>,
    ) -> ProviderResult<ProviderDiscoverySnapshot> {
        use super::super::{ProviderError, ProviderHealthState};
        use crate::protocol::HttpRequest;
        let mut snapshot = self.inventory.discover(context).await?;
        snapshot.discovered_at_ms = super::super::now_ms()?;
        for chunk in snapshot.models.chunks_mut(50) {
            let mut url =
                reqwest::Url::parse("https://api.fal.ai/v1/models/pricing").expect("constant URL");
            for model in chunk.iter() {
                url.query_pairs_mut()
                    .append_pair("endpoint_id", &model.provider_model_id);
            }
            let mut request = HttpRequest::new(reqwest::Method::GET, url.to_string());
            context
                .credential
                .apply(&mut request.headers)
                .map_err(|e| ProviderError::Credential(e.to_string()))?;
            request.max_response_bytes = Some(1024 * 1024);
            request.timeout = Some(std::time::Duration::from_secs(30));
            let response = match self.transport.send(request).await {
                Ok(response) => response,
                Err(_) => {
                    snapshot.health = ProviderHealthState::Degraded;
                    continue;
                }
            };
            if matches!(response.status.as_u16(), 401 | 403) {
                return Err(ProviderError::Credential(
                    "fal pricing authentication failed".into(),
                ));
            }
            if !response.status.is_success() {
                snapshot.health = ProviderHealthState::Degraded;
                continue;
            }
            let body = response
                .json(1024 * 1024)
                .map_err(|e| ProviderError::DiscoveryResponse(e.to_string()))?;
            apply_prices(chunk, &body, snapshot.discovered_at_ms)?;
        }
        validate_discovery(&snapshot)?;
        Ok(snapshot)
    }
}

fn apply_prices(
    models: &mut [super::super::DiscoveredModel],
    body: &serde_json::Value,
    timestamp: i64,
) -> ProviderResult<()> {
    use super::super::ProviderError;
    let prices = body
        .get("prices")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| {
            ProviderError::DiscoveryResponse("fal pricing requires prices array".into())
        })?;
    let mut seen = std::collections::BTreeSet::new();
    for price in prices {
        let id = price
            .get("endpoint_id")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                ProviderError::DiscoveryResponse("fal price missing endpoint_id".into())
            })?;
        if !seen.insert(id) {
            return Err(ProviderError::DiscoveryResponse(
                "fal duplicate price".into(),
            ));
        }
        let Some(model) = models
            .iter_mut()
            .find(|model| model.provider_model_id == id)
        else {
            continue;
        };
        let amount = price
            .get("unit_price")
            .and_then(serde_json::Value::as_f64)
            .filter(|n| n.is_finite() && *n >= 0.0)
            .ok_or_else(|| ProviderError::DiscoveryResponse("fal invalid unit_price".into()))?;
        let currency = price
            .get("currency")
            .and_then(serde_json::Value::as_str)
            .filter(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_uppercase()))
            .ok_or_else(|| ProviderError::DiscoveryResponse("fal invalid currency".into()))?;
        let _unit = match price.get("unit").and_then(serde_json::Value::as_str) {
            Some("image") => "image",
            Some("second") => "second",
            Some("megapixel") => "megapixel",
            _ => continue,
        };
        model.pricing = Some(serde_json::from_value(serde_json::json!({
            "currency":currency,"estimated_cost":amount,
            "source_url":"https://fal.ai/docs/platform-apis/v1/models/pricing", "verified_at":timestamp.to_string()
        })).map_err(|e| ProviderError::DiscoveryResponse(e.to_string()))?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{CatalogBuildOptions, CatalogSnapshot};
    use crate::protocol::{
        fal_queue_adapter, CodecRegistry, ResolvedCredential, FAL_QUEUE_OPERATION_ID,
    };
    use crate::provider::{
        CredentialReference, DiscoveredModel, DiscoveryContext, InventoryBuilder,
        ModelAvailability, ProviderHealthState, ProviderInstanceConfig,
    };
    use buckyos_api::ApiType;
    use serde_json::json;
    use std::collections::BTreeSet;

    fn model<const N: usize>(provider_model_id: &str, api_types: [ApiType; N]) -> DiscoveredModel {
        DiscoveredModel {
            match_id: None,
            provider_model_id: provider_model_id.to_owned(),
            api_types: Some(api_types.into_iter().collect()),
            supported_features: Some(BTreeSet::new()),
            unsupported_features: BTreeSet::new(),
            identity: None,
            variants: None,
            remote_methods: Some(BTreeSet::from([FAL_QUEUE_OPERATION_ID.to_owned()])),
            availability: ModelAvailability::Available,
            deprecated: false,
            pricing: None,
            video: None,
            max_context_tokens: None,
        }
    }

    fn instance() -> ProviderInstanceConfig {
        ProviderInstanceConfig {
            provider_instance_name: "fal-main".to_owned(),
            provider_profile_id: FAL_PROVIDER_PROFILE_ID.to_owned(),
            protocol_adapter_id: FAL_QUEUE_ADAPTER_ID.to_owned(),
            protocol_clients: Vec::new(),
            base_url: fal_connection_contract().default_base_url,
            operation_base_urls: Default::default(),
            credential: CredentialReference {
                reference: "secret://fal/main".to_owned(),
            },
            credential_kind: None,
            provider_rules_id: Some(FAL_PROVIDER_PROFILE_ID.to_owned()),
            region: None,
            workspace: None,
            account: None,
            request_timeout: std::time::Duration::from_secs(120),
            auto_sync_models: true,
            instance_rules: None,
        }
    }

    #[test]
    fn provider_information_and_rules_come_from_builtin_catalog_files() {
        let profile = fal_profile();
        profile.validate().unwrap();
        assert_eq!(profile.provider_profile_id, FAL_PROVIDER_PROFILE_ID);
        assert_eq!(profile.default_protocol_adapter_id, FAL_QUEUE_ADAPTER_ID);
        assert_eq!(profile.credential.kind, CredentialKind::FalKey);
        assert_eq!(profile.discovery_mode, DiscoveryMode::CatalogOnly);
        assert!(profile.default_inventory.is_none());

        let known = fal_known_provider();
        assert_eq!(known.base_url, "https://queue.fal.run");
        assert_eq!(known.ui_hints["credential"]["prefix"], "Key");
        assert_eq!(
            known.ui_hints["instance_fields"]["workspace"],
            json!({"mode": "unsupported"})
        );
        let connection = fal_connection_contract();
        assert_eq!(
            connection.resolve(Default::default()).unwrap().base_url,
            "https://queue.fal.run"
        );

        let rules = fal_provider_rules(7);
        assert_eq!(
            rules.patterns[0].operations["video.upscale"],
            FAL_QUEUE_OPERATION_ID
        );
        assert!(!rules.patterns[0].operations.contains_key("video.generate"));
        assert_eq!(rules.models.len(), 4);

        let files = fal_catalog_files();
        assert_eq!(files.len(), 3);
        assert!(files
            .iter()
            .any(|file| file.kind == CatalogKind::ModelDriver));
        let catalog = CatalogSnapshot::from_current_files(
            crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
            files,
            &CatalogBuildOptions::default(),
        )
        .unwrap();
        assert!(catalog.known_provider(FAL_PROVIDER_PROFILE_ID).is_some());
        assert!(catalog.provider_rules(FAL_PROVIDER_PROFILE_ID).is_some());
        assert_eq!(
            catalog
                .model_driver(FAL_PROVIDER_PROFILE_ID)
                .unwrap()
                .models
                .len(),
            4
        );
    }

    #[tokio::test]
    async fn configured_inventory_is_validated_for_catalog_only_discovery() {
        let profile = fal_profile();
        let instance = instance();
        let configured = ProviderDiscoverySnapshot {
            revision: Some("configured-v1".to_owned()),
            discovered_at_ms: 1,
            health: ProviderHealthState::Healthy,
            models: vec![
                model("vendor/image-upscaler", [ApiType::ImageUpscale]),
                model("vendor/audio-enhancer", [ApiType::AudioEnhance]),
                model("vendor/video-upscaler", [ApiType::VideoUpscale]),
            ],
        };
        let credential = ResolvedCredential::fal_key("secret://fal/main", "secret").unwrap();
        let snapshot = fal_discovery(configured.clone())
            .unwrap()
            .discover(&DiscoveryContext {
                profile: &profile,
                instance: &instance,
                credential: &credential,
            })
            .await
            .unwrap();
        assert_eq!(snapshot, configured);

        let duplicate = ProviderDiscoverySnapshot {
            revision: None,
            discovered_at_ms: 1,
            health: ProviderHealthState::Healthy,
            models: vec![
                model("same", [ApiType::ImageUpscale]),
                model("same", [ApiType::VideoUpscale]),
            ],
        };
        assert!(fal_discovery(duplicate).is_err());
    }

    #[test]
    fn configured_rules_and_adapter_build_complete_inventory_identity() {
        let files = fal_catalog_files();
        let catalog = CatalogSnapshot::from_current_files(
            crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
            files,
            &CatalogBuildOptions::default(),
        )
        .unwrap();
        let (descriptor, registration) = fal_queue_adapter();
        let mut codecs = CodecRegistry::default();
        codecs.register_codecs(descriptor, registration).unwrap();
        let inventory = InventoryBuilder::build(
            &fal_profile(),
            &instance(),
            ProviderDiscoverySnapshot {
                revision: Some("fixture-v1".to_owned()),
                discovered_at_ms: 1,
                health: ProviderHealthState::Healthy,
                models: vec![
                    model("fal-ai/esrgan", [ApiType::ImageUpscale]),
                    model("fal-ai/imageutils/rembg", [ApiType::ImageBackgroundRemove]),
                    model("fal-ai/deepfilternet3", [ApiType::AudioEnhance]),
                    model("fal-ai/video-upscaler", [ApiType::VideoUpscale]),
                ],
            },
            &catalog,
            &codecs,
        )
        .unwrap();
        assert_eq!(inventory.models.len(), 4);
        assert!(inventory
            .models
            .iter()
            .all(|model| model.model_driver_id == "fal"));
        assert_eq!(
            inventory
                .models
                .iter()
                .find(|model| model.provider_model_id == "fal-ai/video-upscaler")
                .unwrap()
                .operation_ids()["video.upscale"],
            FAL_QUEUE_OPERATION_ID
        );
        assert_eq!(inventory.protocol_adapter_id, FAL_QUEUE_ADAPTER_ID);
    }

    #[test]
    fn the_live_fal_price_wins_over_the_ratio_price() {
        let mut files = fal_catalog_files();
        files.extend(
            crate::catalog::pulled_pricing_files()
                .into_iter()
                .filter(|file| {
                    serde_json::from_slice::<serde_json::Value>(&file.contents).unwrap()
                        ["provider_profile_id"]
                        == FAL_PROVIDER_PROFILE_ID
                }),
        );
        let catalog = CatalogSnapshot::from_current_files(
            crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
            files,
            &CatalogBuildOptions::default(),
        )
        .unwrap();
        let (descriptor, registration) = fal_queue_adapter();
        let mut codecs = CodecRegistry::default();
        codecs.register_codecs(descriptor, registration).unwrap();
        let mut models = vec![
            model("fal-ai/esrgan", [ApiType::ImageUpscale]),
            model("fal-ai/deepfilternet3", [ApiType::AudioEnhance]),
        ];
        apply_prices(
            &mut models,
            &json!({"prices": [{"endpoint_id": "fal-ai/esrgan", "unit_price": 0.002, "currency": "USD", "unit": "second"}]}),
            1,
        )
        .unwrap();
        let inventory = InventoryBuilder::build(
            &fal_profile(),
            &instance(),
            ProviderDiscoverySnapshot {
                revision: None,
                discovered_at_ms: 1,
                health: ProviderHealthState::Healthy,
                models,
            },
            &catalog,
            &codecs,
        )
        .unwrap();
        let pricing = |id: &str| {
            inventory
                .models
                .iter()
                .find(|model| model.provider_model_id == id)
                .unwrap()
                .pricing
                .clone()
                .unwrap()
        };
        let live = pricing("fal-ai/esrgan");
        assert_eq!(live.source, crate::provider::PricingSource::Discovery);
        assert_eq!(live.value.estimated_cost, Some(0.002));
        assert!(live.basis.is_none());
        let ratio = pricing("fal-ai/deepfilternet3");
        assert_eq!(ratio.source, crate::provider::PricingSource::ProviderBasis);
        assert_eq!(ratio.basis.unwrap().group, "audio_second");
    }
}
