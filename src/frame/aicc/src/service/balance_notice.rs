//! System Notify of a Provider whose own account has no balance left
//! (`HealthTransition::BalanceExhausted`): the Zone owner is told once per
//! period, until a call of that Provider succeeds again, with the Provider's
//! balance page (`ui_hints.balance_url` of its Known Provider) as the link.
//! The Zone’s own SN links to My SN. When the period ends (a call succeeds,
//! or the Provider's configuration changes) the notice is withdrawn as
//! `resolved`. The periods are kept in memory: a notice sent before a restart
//! of the service is not withdrawn.

use crate::health::HealthTransition;
use crate::runtime::RuntimeState;
use buckyos_api::{
    get_buckyos_api_runtime, join_sentences, notice_text, NotifyCategory, NotifyLevel, NotifySendReq, NotifySource, SN_ACCOUNT_APP_PATH,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

/// `ui_hints` key of a Known Provider: its balance page.
pub(crate) const BALANCE_URL_HINT: &str = "balance_url";
/// Region key of a `balance_url` object for every other region.
const DEFAULT_REGION: &str = "default";
/// How an AICC assigned by the SN is named to the owner.
const SN_DISPLAY_NAME: &str = "BuckyOS SN";
/// Waits before the later attempts to send or withdraw a notice.
const SEND_RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(10), Duration::from_secs(60)];
/// `closed_reason` of a notice whose Provider works again.
const RESOLVED: &str = "resolved";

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
    fn assigned_by_sn(provider_instance_name: &str, own_sn: bool, recharge_url: Option<String>) -> Self {
        Self {
            provider_instance_name: provider_instance_name.to_owned(),
            display_name: SN_DISPLAY_NAME.to_owned(),
            balance_url: if own_sn { Some(SN_ACCOUNT_APP_PATH.into()) } else { recharge_url },
        }
    }

    fn from_snapshot(
        snapshot: &crate::runtime::RuntimeSnapshot,
        provider_instance_name: &str,
    ) -> Self {
        let provider = snapshot.providers.get(provider_instance_name);
        if provider.is_some_and(|p| {
            matches!(p.config.provider_profile_id.as_str(), "sn" | "zone-aicc")
                && crate::provider::ZoneUpstreamIdentity::is_zone_sn(&p.config.base_url)
        }) {
            return Self::assigned_by_sn(provider_instance_name, true, None);
        }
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
            return Self::assigned_by_sn(provider_instance_name, false, recharge_url);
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
    locale: &str,
    provider: &ExhaustedProvider,
    since_ms: u64,
) -> NotifySendReq {
    let name = &provider.display_name;
    let vars = [("name", name.as_str()), ("id", provider.provider_instance_name.as_str())];
    let mut message = vec![
        notice_text(locale, "ai_balance.text", &vars),
        notice_text(
            locale,
            if provider.balance_url.is_some() { "ai_balance.link" } else { "ai_balance.website" },
            &[],
        ),
    ];
    if provider.provider_instance_name != *name {
        message.push(notice_text(locale, "ai_balance.provider", &vars));
    }
    let mut req = NotifySendReq::notice(
        owner,
        notice_text(locale, "ai_balance.title", &vars),
        join_sentences(&message),
        format!(
            "aicc:provider-balance-exhausted:{}:{since_ms}",
            provider.provider_instance_name
        ),
    );
    req.category = Some(NotifyCategory::Todo);
    req.level = Some(NotifyLevel::Timely);
    req.source = Some(NotifySource {
        event_type: Some("ai.provider_balance".into()),
        operation: Some(notice_text(locale, "ai_balance.operation", &vars)),
        link: provider.balance_url.clone(),
        ..Default::default()
    });
    req
}

/// The period of each Provider found without balance: when it started and,
/// once the owner is told, the notice.
#[derive(Default)]
pub(crate) struct BalancePeriods(Mutex<BTreeMap<String, (u64, Option<String>)>>);

impl BalancePeriods {
    fn periods(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, (u64, Option<String>)>> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// A period starts; the notice of one it replaces is to be withdrawn.
    fn start(&self, provider_instance_name: &str, since_ms: u64) -> Option<String> {
        self.periods()
            .insert(provider_instance_name.to_owned(), (since_ms, None))
            .and_then(|(_, notify_id)| notify_id)
    }

    fn is_current(&self, provider_instance_name: &str, since_ms: u64) -> bool {
        self.periods()
            .get(provider_instance_name)
            .is_some_and(|(since, _)| *since == since_ms)
    }

    /// The owner was told of the period; `false` when it is over already:
    /// the notice is to be withdrawn.
    fn told(&self, provider_instance_name: &str, since_ms: u64, notify_id: &str) -> bool {
        match self.periods().get_mut(provider_instance_name) {
            Some((since, notice)) if *since == since_ms => {
                *notice = Some(notify_id.to_owned());
                true
            }
            _ => false,
        }
    }

    /// The period ends; its notice, when the owner was told, is to be withdrawn.
    fn end(&self, provider_instance_name: &str) -> Option<String> {
        self.periods()
            .remove(provider_instance_name)
            .and_then(|(_, notify_id)| notify_id)
    }
}

/// Sends the notice of each Provider found without balance and withdraws it
/// when that is over.
#[derive(Clone)]
pub(crate) struct BalanceNotices {
    runtime: Weak<RuntimeState>,
    periods: Arc<BalancePeriods>,
}

impl BalanceNotices {
    pub(crate) fn new(runtime: Weak<RuntimeState>) -> Self {
        Self {
            runtime,
            periods: Arc::default(),
        }
    }

    /// Called under the health registry's lock: only starts a task.
    pub(crate) fn observe(&self, transition: &HealthTransition) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let provider_instance_name = match transition {
            HealthTransition::BalanceExhausted {
                provider_instance_name,
                ..
            } => provider_instance_name.clone(),
            HealthTransition::BalanceRestored {
                provider_instance_name,
            }
            | HealthTransition::BalanceForgotten {
                provider_instance_name,
            } => {
                if let Some(notify_id) = self.periods.end(provider_instance_name) {
                    handle.spawn(async move { withdraw(&notify_id).await });
                }
                return;
            }
            _ => return,
        };
        let runtime = self.runtime.clone();
        let periods = self.periods.clone();
        let since_ms = super::inference::now_ms();
        let replaced = periods.start(&provider_instance_name, since_ms);
        handle.spawn(async move {
            if let Some(notify_id) = replaced {
                withdraw(&notify_id).await;
            }
            let Some(runtime) = runtime.upgrade() else {
                return;
            };
            let snapshot = runtime.capture().await;
            let provider = ExhaustedProvider::from_snapshot(&snapshot, &provider_instance_name);
            drop(snapshot);
            log::warn!(
                "aicc.provider_balance_exhausted provider={}",
                provider.provider_instance_name
            );
            let sent = retried(
                &format!("notify the owner that Provider {provider_instance_name} has no balance"),
                || async {
                    if !periods.is_current(&provider_instance_name, since_ms) {
                        return Ok(None);
                    }
                    send_to_owner(&provider, since_ms).await.map(Some)
                },
            )
            .await;
            if let Some(Some(notify_id)) = sent {
                if !periods.told(&provider_instance_name, since_ms, &notify_id) {
                    withdraw(&notify_id).await;
                }
            }
        });
    }
}

/// Calls again after each of `SEND_RETRY_DELAYS`; `None` when every attempt failed.
async fn retried<T, F>(what: &str, mut call: impl FnMut() -> F) -> Option<T>
where
    F: Future<Output = Result<T, String>>,
{
    let mut delays = SEND_RETRY_DELAYS.iter();
    loop {
        match call().await {
            Ok(value) => return Some(value),
            Err(error) => match delays.next() {
                Some(delay) => {
                    log::warn!("{what} failed, retrying: {error}");
                    tokio::time::sleep(*delay).await;
                }
                None => {
                    log::error!("{what} failed: {error}");
                    return None;
                }
            },
        }
    }
}

/// The Provider works again: its notice is closed as resolved.
async fn withdraw(notify_id: &str) {
    retried(&format!("withdraw the balance notice {notify_id}"), || async {
        get_buckyos_api_runtime()
            .map_err(|error| error.to_string())?
            .get_msg_center_client()
            .await
            .map_err(|error| error.to_string())?
            .notify_cancel(notify_id, Some(RESOLVED.into()))
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    })
    .await;
}

/// Tells the Zone owner; the id of the notice.
async fn send_to_owner(provider: &ExhaustedProvider, since_ms: u64) -> Result<String, String> {
    let runtime = get_buckyos_api_runtime().map_err(|error| error.to_string())?;
    let config = runtime
        .get_system_config_client()
        .await
        .map_err(|error| error.to_string())?;
    let owner = config
        .get_zone_owner_user_id()
        .await
        .map_err(|error| error.to_string())?;
    let locale = config.get_user_locale(&owner).await;
    runtime
        .get_msg_center_client()
        .await
        .map_err(|error| error.to_string())?
        .notify_send(balance_notice(&owner, locale, provider, since_ms))
        .await
        .map(|view| view.notify_id)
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
        let provider = ExhaustedProvider::assigned_by_sn("sn-ai-provider-default", true, None);
        let req = balance_notice("alice", "en", &provider, 1_796_950_796_047);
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
            Some("/app/my-sn-account")
        );
        assert!(source.app_id.is_none() && source.agent_did.is_none());

        let page = "https://sn.example/recharge";
        let assigned = ExhaustedProvider::assigned_by_sn("sn-aicc-provider", true, Some(page.into()));
        let req = balance_notice("alice", "en", &assigned, 9);
        assert_eq!(req.source.unwrap().link.as_deref(), Some("/app/my-sn-account"));

        let other = ExhaustedProvider::assigned_by_sn("another-sn", false, Some(page.into()));
        assert_eq!(balance_notice("alice", "en", &other, 9).source.unwrap().link.as_deref(), Some(page));

        let bare = ExhaustedProvider {
            provider_instance_name: "my-proxy".into(),
            display_name: "my-proxy".into(),
            balance_url: None,
        };
        let req = balance_notice("alice", "en", &bare, 7);
        let message = req.prompt.message.as_deref().unwrap();
        assert!(message.contains("provider's website") && !message.contains("(Provider:"));
        assert_eq!(req.source.unwrap().link, None);
    }

    #[test]
    fn the_notice_of_a_period_is_withdrawn_when_the_period_ends() {
        let periods = BalancePeriods::default();
        assert_eq!(periods.end("sn"), None, "nothing was told");

        assert_eq!(periods.start("sn", 10), None);
        assert!(periods.is_current("sn", 10));
        assert!(periods.told("sn", 10, "nt-1"));
        assert!(!periods.told("other", 10, "nt-x"));
        assert_eq!(periods.end("other"), None, "another Provider's period");
        assert_eq!(periods.end("sn").as_deref(), Some("nt-1"));
        assert_eq!(periods.end("sn"), None, "withdrawn once");

        // It ends before the owner is told: nothing more is sent, and a
        // notice that went out meanwhile is withdrawn at once.
        assert_eq!(periods.start("sn", 20), None);
        assert_eq!(periods.end("sn"), None);
        assert!(!periods.is_current("sn", 20));
        assert!(!periods.told("sn", 20, "nt-2"));

        // A period that replaces one still open takes its notice along.
        assert_eq!(periods.start("sn", 30), None);
        assert!(periods.told("sn", 30, "nt-3"));
        assert_eq!(periods.start("sn", 40).as_deref(), Some("nt-3"));
        assert!(!periods.told("sn", 30, "nt-3"));
        assert!(periods.told("sn", 40, "nt-4"));
        assert_eq!(periods.end("sn").as_deref(), Some("nt-4"));
    }
}
