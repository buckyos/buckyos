//! Registers the AICC instance `local`, refreshes its inventory when models are installed, removed, or change engine
//! (§4.11, L8-2/L8-3), repairs the instance when AICC lost it or its key, and makes installed models usable: a 0 price
//! and `local` visible to the owner (design/aicc/local_models.md §10).

use crate::service::LocalModels;
use async_trait::async_trait;
use buckyos_api::{
    get_buckyos_api_runtime, policy_methods, AiccPolicy, AiccPolicyView, LmAiccGrants, PolicyBody, PolicyDraft,
    PolicyListRequest, PolicyListResponse, PolicyListScope, PolicySource, PolicySubject, PolicyUpsertRequest,
    PriceEntryInput, PriceGetRequest, PriceGetResponse, PriceUpdateRequest, ProviderAddRequest, ProviderCredential,
    ProviderInstanceType, ProviderListRequest, ProviderPolicy, ProviderRefreshModelsRequest, ProviderUpdateRequest,
    ProviderVisibility, LOCAL_MODELS_AICC_BASE_URL, LOCAL_MODELS_AICC_INSTANCE, LOCAL_MODELS_KNOWN_PROVIDER,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub const AICC_TIMEOUT_MS: u64 = 900_000;

#[async_trait]
pub trait AiccPort: Send + Sync + 'static {
    async fn has_instance(&self) -> Result<bool, String>;
    async fn add_instance(&self, api_key: &str) -> Result<(), String>;
    /// Gives the existing instance the entry key.
    async fn update_key(&self, api_key: &str) -> Result<(), String>;
    async fn refresh(&self) -> Result<(), String>;
    async fn prices(&self) -> Result<PriceGetResponse, String>;
    async fn update_prices(&self, request: PriceUpdateRequest) -> Result<(), String>;
    /// The administrators' policy of `user:<user_id>`.
    async fn user_policy(&self, user_id: &str) -> Result<Option<AiccPolicy>, String>;
    async fn put_policy(&self, request: PolicyUpsertRequest) -> Result<(), String>;
}

pub struct RuntimeAicc;

async fn aicc() -> Result<buckyos_api::AiccClient, String> {
    get_buckyos_api_runtime().map_err(|e| e.to_string())?.get_aicc_client().await.map_err(|e| e.to_string())
}

fn credentials(api_key: &str) -> BTreeMap<String, ProviderCredential> {
    BTreeMap::from([("api_token".to_string(), ProviderCredential::InlineSecret(api_key.to_string()))])
}

#[async_trait]
impl AiccPort for RuntimeAicc {
    async fn has_instance(&self) -> Result<bool, String> {
        let list = aicc().await?.list_providers(ProviderListRequest::new(None)).await.map_err(|e| e.to_string())?;
        Ok(list.providers.iter().any(|p| p.provider_instance_name == LOCAL_MODELS_AICC_INSTANCE))
    }

    async fn add_instance(&self, api_key: &str) -> Result<(), String> {
        let mut req = ProviderAddRequest::new(
            LOCAL_MODELS_AICC_INSTANCE,
            ProviderInstanceType::LocalInference,
            LOCAL_MODELS_KNOWN_PROVIDER,
            LOCAL_MODELS_AICC_BASE_URL,
            credentials(api_key),
        );
        req.timeout_ms = Some(AICC_TIMEOUT_MS);
        aicc().await?.add_provider(req).await.map(|_| ()).map_err(|e| e.to_string())
    }

    async fn update_key(&self, api_key: &str) -> Result<(), String> {
        let client = aicc().await?;
        let list = client.list_providers(ProviderListRequest::new(None)).await.map_err(|e| e.to_string())?;
        let mut req = ProviderUpdateRequest::new(LOCAL_MODELS_AICC_INSTANCE, list.settings_revision);
        req.credential = Some(credentials(api_key));
        client.update_provider(req).await.map(|_| ()).map_err(|e| e.to_string())
    }

    async fn refresh(&self) -> Result<(), String> {
        aicc()
            .await?
            .refresh_provider_models(ProviderRefreshModelsRequest::new(LOCAL_MODELS_AICC_INSTANCE))
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn prices(&self) -> Result<PriceGetResponse, String> {
        aicc().await?.policy_call(policy_methods::PRICE_GET, &PriceGetRequest {}).await.map_err(|e| e.to_string())
    }

    async fn update_prices(&self, request: PriceUpdateRequest) -> Result<(), String> {
        aicc()
            .await?
            .policy_call::<_, PriceGetResponse>(policy_methods::PRICE_UPDATE, &request)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn user_policy(&self, user_id: &str) -> Result<Option<AiccPolicy>, String> {
        let list: PolicyListResponse = aicc()
            .await?
            .policy_call(policy_methods::POLICY_LIST, &PolicyListRequest { scope: PolicyListScope::Manage })
            .await
            .map_err(|e| e.to_string())?;
        let subject = PolicySubject::User(user_id.to_string());
        Ok(list
            .policies
            .into_iter()
            .map(|view| view.policy)
            .find(|p| p.source == PolicySource::Admin && p.subject == subject))
    }

    async fn put_policy(&self, request: PolicyUpsertRequest) -> Result<(), String> {
        aicc()
            .await?
            .policy_call::<_, AiccPolicyView>(policy_methods::POLICY_UPSERT, &request)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// Adds the instance only when it is missing: every `provider.add` makes AICC probe all instances. With `repair`, an
/// instance that is there gets the entry key again (it may hold an old one).
pub async fn register(svc: &LocalModels, port: &dyn AiccPort, repair: bool) -> Result<(), String> {
    let key = svc.settings().api_key;
    if !port.has_instance().await? {
        port.add_instance(&key).await?;
        log::info!("AICC instance `{LOCAL_MODELS_AICC_INSTANCE}` added");
    } else if repair {
        port.update_key(&key).await?;
        log::info!("AICC instance `{LOCAL_MODELS_AICC_INSTANCE}` given the entry key again");
    }
    Ok(())
}

pub fn price_key(served_name: &str) -> String {
    format!("exact:{served_name}@{LOCAL_MODELS_AICC_INSTANCE}")
}

/// Every rate of a price list entry is 0 (an entry with anything else, such as tiers, is not).
fn zero_price(pricing: &Value) -> bool {
    pricing
        .as_object()
        .is_some_and(|o| o.iter().all(|(k, v)| k == "currency" || v.as_f64().is_some_and(|n| n == 0.0)))
}

/// AICC has no price for the model (any of its variants), from any entry or the Provider.
fn unpriced(prices: &PriceGetResponse, served_name: &str) -> bool {
    let exact = format!("{served_name}@{LOCAL_MODELS_AICC_INSTANCE}");
    let variant = format!("{served_name}:");
    let suffix = format!("@{LOCAL_MODELS_AICC_INSTANCE}");
    prices.unpriced_models.iter().any(|m| *m == exact || (m.starts_with(&variant) && m.ends_with(&suffix)))
}

/// A model without a price cannot be used (no price is not free, design/aicc/aicc_user_policy.md §3), and a new Zone
/// shows no Provider to anyone. So for each installed model: a 0 price `exact:<served_name>@local` when AICC has none
/// for it, and `local` visible in its owner's `user:` policy unless that policy already decides about `local`. What was
/// written is remembered: a model's 0 price goes with the model when it is uninstalled (only while it is still 0), and
/// neither is written again after an administrator removed it.
pub async fn grant(svc: &LocalModels, port: &dyn AiccPort) -> Result<(), String> {
    let snap = svc.snapshot(svc.config.poll).await?;
    let served: Vec<(String, String)> = snap
        .served()
        .into_iter()
        .filter_map(|s| s.model.as_ref().map(|m| (m.served_name.clone(), s.owner_user_id.clone())))
        .collect();
    let mut grants: LmAiccGrants = svc.settings().aicc_grants;
    let before = grants.clone();
    let installed: BTreeSet<String> = served.iter().map(|(name, _)| price_key(name)).collect();
    let gone: Vec<String> = grants.prices.iter().filter(|k| !installed.contains(*k)).cloned().collect();
    let new: Vec<&String> = served.iter().map(|(name, _)| name).filter(|n| !grants.prices.contains(&price_key(n))).collect();
    if !gone.is_empty() || !new.is_empty() {
        let prices = port.prices().await?;
        let entry = |key: &str| prices.entries.iter().find(|e| e.entry_key == key);
        let upserts: Vec<PriceEntryInput> = new
            .into_iter()
            .filter(|name| entry(&price_key(name)).is_none() && unpriced(&prices, name))
            .map(|name| PriceEntryInput {
                entry_key: price_key(name),
                pricing: json!({"input_token": 0, "output_token": 0}),
                note: Some("local model: free, set by local-models".to_string()),
            })
            .collect();
        let deletes: Vec<String> = gone.iter().filter(|k| entry(k).is_some_and(|e| zero_price(&e.pricing))).cloned().collect();
        if !upserts.is_empty() || !deletes.is_empty() {
            let request = PriceUpdateRequest {
                expected_revision: prices.revision,
                upserts: upserts.clone(),
                deletes: deletes.clone(),
                credit_rates: None,
            };
            port.update_prices(request).await?;
            for key in &deletes {
                log::info!("{key}: model uninstalled, its 0 price removed");
            }
            for input in &upserts {
                log::info!("{}: no price, set to 0", input.entry_key);
            }
        }
        for key in gone {
            grants.prices.remove(&key);
        }
        grants.prices.extend(upserts.into_iter().map(|u| u.entry_key));
    }
    let owners: BTreeSet<&String> = served.iter().map(|(_, owner)| owner).filter(|o| !grants.visibility.contains(*o)).collect();
    for owner in owners {
        let policy = port.user_policy(owner).await?;
        let decided = policy
            .as_ref()
            .is_some_and(|p| p.body.providers.contains_key(LOCAL_MODELS_AICC_INSTANCE) || p.body.all_providers == Some(true));
        if !decided {
            let mut body = policy.as_ref().map(|p| p.body.clone()).unwrap_or_else(PolicyBody::default);
            body.providers.insert(
                LOCAL_MODELS_AICC_INSTANCE.to_string(),
                ProviderPolicy { visible: Some(ProviderVisibility::AllModels), ..Default::default() },
            );
            let request = PolicyUpsertRequest {
                draft: PolicyDraft {
                    source: Some(PolicySource::Admin),
                    subject: PolicySubject::User(owner.clone()),
                    enabled: policy.as_ref().is_none_or(|p| p.enabled),
                    body,
                },
                expected_version: policy.as_ref().map(|p| p.version),
            };
            port.put_policy(request).await?;
            log::info!("user:{owner}: `{LOCAL_MODELS_AICC_INSTANCE}` made visible");
        }
        grants.visibility.insert(owner.clone());
    }
    if grants != before {
        svc.update_settings(|s| s.aicc_grants = grants).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub async fn run(svc: Arc<LocalModels>, port: Arc<dyn AiccPort>) {
    let mut delay = svc.config.aicc_retry_initial;
    loop {
        match register(&svc, port.as_ref(), false).await {
            Ok(()) => break,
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
        let mut repaired = false;
        loop {
            match port.refresh().await {
                Ok(()) => {
                    log::info!("AICC inventory of `{LOCAL_MODELS_AICC_INSTANCE}` refreshed");
                    match grant(&svc, port.as_ref()).await {
                        Ok(()) => break,
                        Err(e) => log::warn!("prices and visibility of local models not set ({e}); retrying in {} s", delay.as_secs()),
                    }
                }
                Err(e) => {
                    log::warn!("refreshing AICC models failed ({e}); retrying in {} s", delay.as_secs());
                    // The instance may have been deleted, or may hold an old key.
                    if !repaired {
                        match register(&svc, port.as_ref(), true).await {
                            Ok(()) => {
                                repaired = true;
                                continue;
                            }
                            Err(e) => log::warn!("repairing the AICC instance failed ({e})"),
                        }
                    }
                }
            }
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(svc.config.aicc_retry_max);
        }
    }
}
