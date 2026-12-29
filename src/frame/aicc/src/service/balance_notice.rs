//! System Notify of a Provider whose own account has no balance left
//! (`HealthTransition::BalanceExhausted`): the Zone owner is told once per
//! period, until a call of that Provider succeeds again, with the Provider's
//! balance page (`ui_hints.balance_url` of its Known Provider) as the link.
//! The page usually also has the top-up entry. An AICC the Zone's SN assigned
//! is named as the SN, and the link is the top-up page the SN gave.

use crate::health::HealthTransition;
use crate::runtime::RuntimeState;
use buckyos_api::{
    get_buckyos_api_runtime, NotifyCategory, NotifyLevel, NotifySendReq, NotifySource,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};
use std::time::Duration;

/// `ui_hints` key of a Known Provider: its balance page.
pub(crate) const BALANCE_URL_HINT: &str = "balance_url";
/// Region key of a `balance_url` object for every other region.
const DEFAULT_REGION: &str = "default";
/// How an AICC assigned by the SN is named to the owner.
const SN_DISPLAY_NAME: &str = "BuckyOS SN";
/// Waits before the later attempts to send a notice.
const SEND_RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(10), Duration::from_secs(60)];

/// The balance page of a Provider instance. `ui_hints.balance_url` is a URL
/// template (`{origin}`: scheme and host of the instance's base URL,
/// `{base}`: the base URL), or an object of such templates by region
/// (`default` for the others). Only http(s) URLs are links.
pub(crate) fn balance_url(
    ui_hints: &BTreeMap<String, Value>,
    base_url: &str,
    region: Option<&str>,
) -> Option<String> {
    let template = match ui_hints.get(BALANCE_URL_HINT)? {
        Value::String(template) => template.as_str(),
        Value::Object(by_region) => region
            .and_then(|region| by_region.get(region))
            .or_else(|| by_region.get(DEFAULT_REGION))?
            .as_str()?,
        _ => return None,
    };
    let base = reqwest::Url::parse(base_url).ok();
    let mut url = template.to_owned();
    if url.contains("{origin}") {
        url = url.replace("{origin}", &base.as_ref()?.origin().ascii_serialization());
    }
    if url.contains("{base}") {
        base.as_ref()?;
        url = url.replace("{base}", base_url.trim_end_matches('/'));
    }
    let parsed = reqwest::Url::parse(&url).ok()?;
    matches!(parsed.scheme(), "http" | "https").then_some(url)
}

/// What the notice says about one Provider instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExhaustedProvider {
    pub provider_instance_name: String,
    pub display_name: String,
    pub balance_url: Option<String>,
}

impl ExhaustedProvider {
    /// An AICC the Zone's SN assigned: named as the SN, with the top-up page
    /// the SN gave, if it gave one.
    fn assigned_by_sn(provider_instance_name: &str, recharge_url: Option<String>) -> Self {
        Self {
            provider_instance_name: provider_instance_name.to_owned(),
            display_name: SN_DISPLAY_NAME.to_owned(),
            balance_url: recharge_url,
        }
    }

    fn from_snapshot(
        snapshot: &crate::runtime::RuntimeSnapshot,
        provider_instance_name: &str,
    ) -> Self {
        let provider = snapshot.providers.get(provider_instance_name);
        let assigned = provider.and_then(|provider| {
            provider
                .upstream_status()
                .map(|status| status.recharge_url)
                .or_else(|| {
                    let upstream = provider.inventory.upstream.as_ref()?;
                    Some(upstream.recharge_url.clone())
                })
        });
        if let Some(recharge_url) = assigned {
            return Self::assigned_by_sn(provider_instance_name, recharge_url);
        }
        let display_name = provider
            .map(|provider| provider.profile.display_name.clone())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| provider_instance_name.to_owned());
        let balance_url = provider.and_then(|provider| {
            let known = snapshot
                .catalog
                .known_provider(&provider.config.provider_profile_id)?;
            balance_url(
                &known.ui_hints,
                &provider.config.base_url,
                provider.config.region.as_deref(),
            )
        });
        Self {
            provider_instance_name: provider_instance_name.to_owned(),
            display_name,
            balance_url,
        }
    }
}

/// The notice to the Zone owner; `since_ms` (when the period started) keeps
/// it one notice per period.
pub(crate) fn balance_notice(
    owner: &str,
    provider: &ExhaustedProvider,
    since_ms: u64,
) -> NotifySendReq {
    let name = &provider.display_name;
    let mut message = format!(
        "{name} has no balance left, so AI calls through it fail (Agents, media understanding and other AI features) until the account is topped up."
    );
    message.push_str(if provider.balance_url.is_some() {
        " Open the link to check the balance and top it up."
    } else {
        " Check the balance on the provider's website."
    });
    if provider.provider_instance_name != *name {
        message.push_str(&format!(" (Provider: {})", provider.provider_instance_name));
    }
    let mut req = NotifySendReq::notice(
        owner,
        format!("AI Token balance used up: {name}"),
        message,
        format!(
            "aicc:provider-balance-exhausted:{}:{since_ms}",
            provider.provider_instance_name
        ),
    );
    req.category = Some(NotifyCategory::Todo);
    req.level = Some(NotifyLevel::Timely);
    req.source = Some(NotifySource {
        event_type: Some("ai.provider_balance".into()),
        operation: Some(format!("AI provider {name}")),
        link: provider.balance_url.clone(),
        ..Default::default()
    });
    req
}

/// Sends the notice of each Provider found without balance.
#[derive(Clone)]
pub(crate) struct BalanceNotices {
    runtime: Weak<RuntimeState>,
}

impl BalanceNotices {
    pub(crate) fn new(runtime: Weak<RuntimeState>) -> Self {
        Self { runtime }
    }

    /// Called under the health registry's lock: only starts a task.
    pub(crate) fn observe(&self, transition: &HealthTransition) {
        let HealthTransition::BalanceExhausted {
            provider_instance_name,
            ..
        } = transition
        else {
            return;
        };
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let runtime = self.runtime.clone();
        let provider_instance_name = provider_instance_name.clone();
        let since_ms = super::inference::now_ms();
        handle.spawn(async move {
            let Some(runtime) = runtime.upgrade() else {
                return;
            };
            let snapshot = runtime.capture().await;
            let provider = ExhaustedProvider::from_snapshot(&snapshot, &provider_instance_name);
            drop(snapshot);
            log::warn!(
                "aicc.provider_balance_exhausted provider={} balance_url={}",
                provider.provider_instance_name,
                provider.balance_url.as_deref().unwrap_or("-")
            );
            let mut delays = SEND_RETRY_DELAYS.iter();
            loop {
                match send_to_owner(&provider, since_ms).await {
                    Ok(()) => return,
                    Err(error) => match delays.next() {
                        Some(delay) => {
                            log::warn!(
                                "notify the owner that Provider {} has no balance failed, retrying: {error}",
                                provider.provider_instance_name
                            );
                            tokio::time::sleep(*delay).await;
                        }
                        None => {
                            log::error!(
                                "notify the owner that Provider {} has no balance failed: {error}",
                                provider.provider_instance_name
                            );
                            return;
                        }
                    },
                }
            }
        });
    }
}

async fn send_to_owner(provider: &ExhaustedProvider, since_ms: u64) -> Result<(), String> {
    let runtime = get_buckyos_api_runtime().map_err(|error| error.to_string())?;
    let owner = runtime
        .get_system_config_client()
        .await
        .map_err(|error| error.to_string())?
        .get_zone_owner_user_id()
        .await
        .map_err(|error| error.to_string())?;
    runtime
        .get_msg_center_client()
        .await
        .map_err(|error| error.to_string())?
        .notify_send(balance_notice(&owner, provider, since_ms))
        .await
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hints(value: Value) -> BTreeMap<String, Value> {
        BTreeMap::from([(BALANCE_URL_HINT.to_owned(), value)])
    }

    #[test]
    fn the_balance_page_follows_the_instance_base_url_and_region() {
        let sn = hints(json!("{origin}/billing/ai-token"));
        assert_eq!(
            balance_url(&sn, "https://sn.buckyos.ai/api/v1/ai", None).as_deref(),
            Some("https://sn.buckyos.ai/billing/ai-token")
        );
        // A test SN links to its own host.
        assert_eq!(
            balance_url(&sn, "http://sn.test.local:8080/api/v1/ai/", None).as_deref(),
            Some("http://sn.test.local:8080/billing/ai-token")
        );
        assert_eq!(
            balance_url(&hints(json!("{base}/billing")), "https://x.test/v1/", None).as_deref(),
            Some("https://x.test/v1/billing")
        );

        let regional = hints(json!({
            "china": "https://platform.example.cn/balance",
            "default": "https://platform.example.com/balance",
        }));
        assert_eq!(
            balance_url(&regional, "https://api.example.cn", Some("china")).as_deref(),
            Some("https://platform.example.cn/balance")
        );
        assert_eq!(
            balance_url(&regional, "https://api.example.com", Some("global")).as_deref(),
            Some("https://platform.example.com/balance")
        );
        assert_eq!(
            balance_url(&regional, "https://api.example.com", None).as_deref(),
            Some("https://platform.example.com/balance")
        );

        assert_eq!(balance_url(&BTreeMap::new(), "https://x.test", None), None);
        assert_eq!(
            balance_url(
                &hints(json!({"china": "https://a.cn"})),
                "https://x.test",
                Some("global")
            ),
            None
        );
        assert_eq!(
            balance_url(&hints(json!("javascript:alert(1)")), "https://x.test", None),
            None
        );
        assert_eq!(
            balance_url(&hints(json!("/billing")), "https://x.test", None),
            None
        );
        assert_eq!(balance_url(&hints(json!(42)), "https://x.test", None), None);
    }

    #[test]
    fn the_owner_is_told_once_per_period_with_the_balance_page() {
        let provider = ExhaustedProvider {
            provider_instance_name: "sn-ai-provider-default".into(),
            display_name: "BuckyOS SN".into(),
            balance_url: Some("https://sn.buckyos.ai/billing/ai-token".into()),
        };
        let req = balance_notice("alice", &provider, 1_796_950_796_047);
        assert_eq!(req.to_user, "alice");
        assert_eq!(req.kind, buckyos_api::NotifyKind::Notice);
        assert_eq!(req.category, Some(NotifyCategory::Todo));
        assert_eq!(req.level, Some(NotifyLevel::Timely));
        assert_eq!(
            req.idempotency_key,
            "aicc:provider-balance-exhausted:sn-ai-provider-default:1796950796047"
        );
        assert_eq!(
            req.prompt.title.as_deref(),
            Some("AI Token balance used up: BuckyOS SN")
        );
        let message = req.prompt.message.as_deref().unwrap();
        assert!(message.contains("Open the link"), "{message}");
        assert!(
            message.ends_with("(Provider: sn-ai-provider-default)"),
            "{message}"
        );
        let source = req.source.unwrap();
        assert_eq!(
            source.link.as_deref(),
            Some("https://sn.buckyos.ai/billing/ai-token")
        );
        assert!(source.app_id.is_none() && source.agent_did.is_none());

        // An AICC the SN assigned is named as the SN and links to the top-up
        // page the SN gave; without one there is no link.
        let assigned = ExhaustedProvider::assigned_by_sn(
            "sn-aicc-provider",
            Some("https://sn.buckyos.ai/recharge?u=alice".into()),
        );
        let req = balance_notice("alice", &assigned, 9);
        assert_eq!(
            req.prompt.title.as_deref(),
            Some("AI Token balance used up: BuckyOS SN")
        );
        assert_eq!(
            req.source.unwrap().link.as_deref(),
            Some("https://sn.buckyos.ai/recharge?u=alice")
        );
        let req = balance_notice(
            "alice",
            &ExhaustedProvider::assigned_by_sn("sn-aicc-provider", None),
            9,
        );
        assert_eq!(req.source.unwrap().link, None);
        assert!(req.prompt.message.unwrap().contains("provider's website"));

        let bare = ExhaustedProvider {
            provider_instance_name: "my-proxy".into(),
            display_name: "my-proxy".into(),
            balance_url: None,
        };
        let req = balance_notice("alice", &bare, 7);
        let message = req.prompt.message.as_deref().unwrap();
        assert!(message.contains("provider's website") && !message.contains("(Provider:"));
        assert_eq!(req.source.unwrap().link, None);
    }
}
