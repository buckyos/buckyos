//! Registers the AICC instance `local` once and refreshes its inventory when models
//! are installed, removed, or change engine (§4.11, L8-2/L8-3).

use crate::service::LocalModels;
use async_trait::async_trait;
use buckyos_api::{
    get_buckyos_api_runtime, ProviderAddRequest, ProviderCredential, ProviderInstanceType, ProviderListRequest,
    ProviderRefreshModelsRequest, LOCAL_MODELS_AICC_BASE_URL, LOCAL_MODELS_AICC_INSTANCE, LOCAL_MODELS_KNOWN_PROVIDER,
};
use std::collections::BTreeMap;
use std::sync::Arc;

pub const AICC_TIMEOUT_MS: u64 = 900_000;

#[async_trait]
pub trait AiccPort: Send + Sync + 'static {
    async fn has_instance(&self) -> Result<bool, String>;
    async fn add_instance(&self, api_key: &str) -> Result<(), String>;
    async fn refresh(&self) -> Result<(), String>;
}

pub struct RuntimeAicc;

async fn aicc() -> Result<buckyos_api::AiccClient, String> {
    get_buckyos_api_runtime().map_err(|e| e.to_string())?.get_aicc_client().await.map_err(|e| e.to_string())
}

#[async_trait]
impl AiccPort for RuntimeAicc {
    async fn has_instance(&self) -> Result<bool, String> {
        let list = aicc().await?.list_providers(ProviderListRequest::new(None)).await.map_err(|e| e.to_string())?;
        Ok(list.providers.iter().any(|p| p.provider_instance_name == LOCAL_MODELS_AICC_INSTANCE))
    }

    async fn add_instance(&self, api_key: &str) -> Result<(), String> {
        let credentials = BTreeMap::from([("api_token".to_string(), ProviderCredential::InlineSecret(api_key.to_string()))]);
        let mut req = ProviderAddRequest::new(
            LOCAL_MODELS_AICC_INSTANCE,
            ProviderInstanceType::LocalInference,
            LOCAL_MODELS_KNOWN_PROVIDER,
            LOCAL_MODELS_AICC_BASE_URL,
            credentials,
        );
        req.timeout_ms = Some(AICC_TIMEOUT_MS);
        aicc().await?.add_provider(req).await.map(|_| ()).map_err(|e| e.to_string())
    }

    async fn refresh(&self) -> Result<(), String> {
        aicc()
            .await?
            .refresh_provider_models(ProviderRefreshModelsRequest::new(LOCAL_MODELS_AICC_INSTANCE))
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// Adds the instance only when it is missing: every `provider.add` makes AICC probe all instances.
pub async fn register(svc: &LocalModels, port: &dyn AiccPort) -> Result<bool, String> {
    if port.has_instance().await? {
        return Ok(false);
    }
    port.add_instance(&svc.settings().api_key).await?;
    log::info!("AICC instance `{LOCAL_MODELS_AICC_INSTANCE}` added");
    Ok(true)
}

pub async fn run(svc: Arc<LocalModels>, port: Arc<dyn AiccPort>) {
    let mut delay = svc.config.aicc_retry_initial;
    loop {
        match register(&svc, port.as_ref()).await {
            Ok(_) => break,
            Err(e) => {
                log::warn!("AICC instance `{LOCAL_MODELS_AICC_INSTANCE}` not registered yet ({e}); retrying in {} s", delay.as_secs());
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(svc.config.aicc_retry_max);
            }
        }
    }
    // Once right after start so AICC picks the entry up without waiting for its own retry.
    let mut pending = true;
    loop {
        if !pending {
            svc.inventory_changed.notified().await;
        }
        pending = false;
        let mut delay = svc.config.aicc_retry_initial;
        loop {
            match port.refresh().await {
                Ok(()) => {
                    log::info!("AICC inventory of `{LOCAL_MODELS_AICC_INSTANCE}` refreshed");
                    break;
                }
                Err(e) => {
                    log::warn!("refreshing AICC models failed ({e}); retrying in {} s", delay.as_secs());
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(svc.config.aicc_retry_max);
                }
            }
        }
    }
}
