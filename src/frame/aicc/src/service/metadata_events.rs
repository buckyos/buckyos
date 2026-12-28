//! Events for what a metadata update changed for the Zone: a usecase whose
//! default model is another one now, and models that became usable or
//! unusable for Credit-billed callers because their price appeared or went
//! away (notepads/aicc-config-subscription-todo.md §6.2.1).

use super::events::AiccEventLog;
use super::{PolicyService, RuntimeInferencePort};
use crate::catalog::{CatalogItemProvenance, CatalogKind, CatalogSnapshot};
use crate::runtime::RuntimeState;
use buckyos_api::AiccEventLevel;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(crate) const EVENT_DEFAULT_MODEL_CHANGED: &str = "metadata_default_model_changed";
pub(crate) const EVENT_MODEL_PRICED: &str = "metadata_model_priced";
pub(crate) const EVENT_MODEL_UNPRICED: &str = "metadata_model_unpriced";

/// What the Zone saw at one metadata generation.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MetadataView {
    pub generation: u64,
    pub defaults: BTreeMap<String, Option<String>>,
    pub unpriced: BTreeSet<String>,
    pub sources: BTreeMap<(CatalogKind, String), CatalogItemProvenance>,
}

pub(crate) struct MetadataChangeObserver {
    runtime: Arc<RuntimeState>,
    inference: Arc<RuntimeInferencePort>,
    policy: Arc<PolicyService>,
    events: Arc<AiccEventLog>,
}

impl MetadataChangeObserver {
    pub(crate) fn new(
        runtime: Arc<RuntimeState>,
        inference: Arc<RuntimeInferencePort>,
        policy: Arc<PolicyService>,
        events: Arc<AiccEventLog>,
    ) -> Self {
        Self {
            runtime,
            inference,
            policy,
            events,
        }
    }

    pub(crate) async fn observe(&self) -> Option<MetadataView> {
        let snapshot = self.runtime.capture().await;
        let defaults = self.inference.zone_default_models().await.ok()?;
        let unpriced = self.policy.unpriced_models(&snapshot).await.ok()?;
        Some(MetadataView {
            generation: snapshot.metadata_target_seq,
            defaults,
            unpriced,
            sources: provenance_of(&snapshot.catalog),
        })
    }

    pub(crate) fn report(&self, before: &MetadataView, after: &MetadataView) {
        for (level, kind, message, details) in metadata_change_events(before, after) {
            self.events.record(level, kind, message, details);
        }
    }
}

fn provenance_of(
    catalog: &CatalogSnapshot,
) -> BTreeMap<(CatalogKind, String), CatalogItemProvenance> {
    catalog.provenances().clone()
}

/// Where the items that changed between the two views came from, e.g.
/// `did:web:buckyos.org 2026-12-03`, `预装 2026-11-29`, `本机覆盖 system_config`.
fn change_sources(before: &MetadataView, after: &MetadataView) -> Vec<String> {
    let mut sources = BTreeSet::new();
    for (key, provenance) in &after.sources {
        if before.sources.get(key).map(|old| &old.obj_id) == Some(&provenance.obj_id) {
            continue;
        }
        sources.insert(match &provenance.origin {
            config_feed::ItemOrigin::Publisher { did, .. } => {
                format!("{did} {}", release_date(provenance.iat))
            }
            config_feed::ItemOrigin::Preinstalled => {
                format!("预装 {}", release_date(provenance.iat))
            }
            config_feed::ItemOrigin::Local { layer_id } => format!("本机覆盖 {layer_id}"),
        });
    }
    if before.sources.keys().any(|key| !after.sources.contains_key(key)) {
        sources.insert("配置项被移除".to_string());
    }
    sources.into_iter().collect()
}

fn release_date(iat: u64) -> String {
    let days = (iat / 86_400) as i64;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn model_label(model: &Option<String>) -> &str {
    model.as_deref().unwrap_or("无可用模型")
}

pub(crate) fn metadata_change_events(
    before: &MetadataView,
    after: &MetadataView,
) -> Vec<(AiccEventLevel, &'static str, String, serde_json::Value)> {
    if before.generation == after.generation {
        return Vec::new();
    }
    let sources = change_sources(before, after);
    let source_text = if sources.is_empty() {
        String::new()
    } else {
        format!("，来源：{}", sources.join("、"))
    };
    let mut events = Vec::new();
    for (usecase, model) in &after.defaults {
        let Some(previous) = before.defaults.get(usecase) else {
            continue;
        };
        if previous == model {
            continue;
        }
        events.push((
            AiccEventLevel::Info,
            EVENT_DEFAULT_MODEL_CHANGED,
            format!(
                "metadata 更新：{usecase} 从 {} 换成 {}{source_text}",
                model_label(previous),
                model_label(model)
            ),
            json!({
                "usecase": usecase,
                "from": previous,
                "to": model,
                "generation": after.generation,
                "sources": sources,
            }),
        ));
    }
    for model in before.unpriced.difference(&after.unpriced) {
        events.push((
            AiccEventLevel::Info,
            EVENT_MODEL_PRICED,
            format!("metadata 更新：{model} 有了价格，按 Credit 计费的用户可以使用{source_text}"),
            json!({ "exact_model": model, "generation": after.generation, "sources": sources }),
        ));
    }
    for model in after.unpriced.difference(&before.unpriced) {
        events.push((
            AiccEventLevel::Warning,
            EVENT_MODEL_UNPRICED,
            format!("metadata 更新：{model} 没有价格了，按 Credit 计费的用户不能使用{source_text}"),
            json!({ "exact_model": model, "generation": after.generation, "sources": sources }),
        ));
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provenance(obj_id: &str, origin: config_feed::ItemOrigin, iat: u64) -> CatalogItemProvenance {
        CatalogItemProvenance {
            iat,
            obj_id: obj_id.into(),
            origin,
        }
    }

    fn view(
        generation: u64,
        coding: Option<&str>,
        unpriced: &[&str],
        tree: CatalogItemProvenance,
    ) -> MetadataView {
        MetadataView {
            generation,
            defaults: BTreeMap::from([
                ("llm.code".to_string(), coding.map(str::to_string)),
                ("llm.chat".to_string(), Some("glm-5@glm".to_string())),
            ]),
            unpriced: unpriced.iter().map(|model| model.to_string()).collect(),
            sources: BTreeMap::from([((CatalogKind::LogicalTree, "default".to_string()), tree)]),
        }
    }

    #[test]
    fn a_changed_default_and_new_prices_are_reported_with_their_source() {
        let before = view(
            27,
            Some("gpt-a@openai"),
            &["gpt-b@openai", "claude@claude"],
            provenance("cfgitem:1", config_feed::ItemOrigin::Preinstalled, 1_795_900_000),
        );
        let after = view(
            28,
            Some("gpt-b@openai"),
            &["claude@claude", "kimi@kimi"],
            provenance(
                "cfgitem:2",
                config_feed::ItemOrigin::Publisher {
                    did: "did:web:buckyos.org".into(),
                    snapshot_iat: 1_796_300_000,
                },
                1_796_256_000,
            ),
        );

        let events = metadata_change_events(&before, &after);

        assert_eq!(events.len(), 3);
        assert_eq!(events[0].1, EVENT_DEFAULT_MODEL_CHANGED);
        assert_eq!(
            events[0].2,
            "metadata 更新：llm.code 从 gpt-a@openai 换成 gpt-b@openai，来源：did:web:buckyos.org 2026-12-03"
        );
        assert_eq!(events[1].1, EVENT_MODEL_PRICED);
        assert_eq!(events[1].3["exact_model"], "gpt-b@openai");
        assert_eq!(events[2].1, EVENT_MODEL_UNPRICED);
        assert_eq!(events[2].3["exact_model"], "kimi@kimi");
    }

    #[test]
    fn the_same_generation_reports_nothing() {
        let tree = provenance("cfgitem:1", config_feed::ItemOrigin::Preinstalled, 1);
        let before = view(27, Some("gpt-a@openai"), &[], tree.clone());
        let after = view(27, None, &["x"], tree);
        assert!(metadata_change_events(&before, &after).is_empty());
    }

    #[test]
    fn release_dates_are_civil_dates() {
        assert_eq!(release_date(0), "1970-01-01");
        assert_eq!(release_date(1_795_910_400), "2026-11-29");
    }
}
