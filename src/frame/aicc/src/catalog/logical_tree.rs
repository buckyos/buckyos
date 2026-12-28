//! The `logical_tree` catalog (design/aicc/aicc 逻辑模型目录.md): checks of the
//! file on its own, checks against the Model Drivers of the same snapshot,
//! and the registry inputs it gives.
//!
//! What only the current Model Drivers can tell is left to the registry: a
//! reference to a specification no Model Driver declares is dropped there
//! and reported (`service/model_defaults.rs`), it does not make the catalog
//! invalid.

use super::*;
use crate::model::{api_namespace, LogicalModelDefinition, MountMode};
use buckyos_api::{
    AiccLogicalNodeOverlay, AiccPolicyConfig, AiccRouteOverlay, ApiType, LogicalItem, ModelDisable,
    AICC_FALLBACK_LLM,
};

/// The only item of the `logical_tree` kind.
pub(crate) const DEFAULT_LOGICAL_TREE: &str = "default";
pub(super) const LOGICAL_TREE_SCHEMA_VERSION: u32 = 1;

fn valid_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-')
}

/// Dot-separated segments; no `@` (exact models are local) and no `:`
/// (presets belong to families, which tasks do not reference).
fn valid_path(path: &str) -> bool {
    path.split('.').all(valid_segment)
}

fn namespace(path: &str) -> &str {
    path.split('.').next().unwrap_or_default()
}

fn valid_weight(weight: f64) -> bool {
    weight.is_finite() && weight >= 0.0
}

/// Every overlay node with its full path, parents first.
fn flatten(tree: &BTreeMap<String, LogicalTreeNode>) -> Vec<(String, &LogicalTreeNode)> {
    fn visit<'a>(
        tree: &'a BTreeMap<String, LogicalTreeNode>,
        parent: Option<&str>,
        result: &mut Vec<(String, &'a LogicalTreeNode)>,
    ) {
        for (segment, node) in tree {
            let path =
                parent.map_or_else(|| segment.clone(), |parent| format!("{parent}.{segment}"));
            result.push((path.clone(), node));
            visit(&node.children, Some(&path), result);
        }
    }
    let mut result = Vec::new();
    visit(tree, None, &mut result);
    result
}

/// The checks that need only the file (a configuration item on its own).
pub(crate) fn validate_logical_tree(catalog: &LogicalTreeCatalog) -> Result<(), CatalogBuildError> {
    let owner = format!("logical tree {}", catalog.catalog_id);
    let invalid = |field: &'static str, reason: String| CatalogBuildError::InvalidValue {
        owner: owner.clone(),
        field,
        reason,
    };
    if catalog.format != LOGICAL_TREE_FORMAT {
        return Err(CatalogBuildError::InvalidFormat {
            kind: CatalogKind::LogicalTree,
            id: catalog.catalog_id.clone(),
            expected: LOGICAL_TREE_FORMAT,
            actual: catalog.format.clone(),
        });
    }
    if catalog.schema_version != LOGICAL_TREE_SCHEMA_VERSION {
        return Err(CatalogBuildError::UnsupportedSchema {
            kind: CatalogKind::LogicalTree,
            id: catalog.catalog_id.clone(),
            schema_version: catalog.schema_version,
            schema_revision: 0,
        });
    }
    if catalog.catalog_id != DEFAULT_LOGICAL_TREE {
        return Err(invalid(
            "catalog_id",
            format!("the logical tree is one item, `{DEFAULT_LOGICAL_TREE}`"),
        ));
    }

    let mut tasks = BTreeMap::new();
    for task in &catalog.tasks {
        let path = task.path.as_str();
        if !valid_path(path) {
            return Err(invalid("tasks.path", format!("invalid path `{path}`")));
        }
        if namespace(path) != api_namespace(task.api_type) {
            return Err(invalid(
                "tasks.api_type",
                format!("{path} is outside the namespace of its API type"),
            ));
        }
        if namespace(path) == "llm" && task.mount_mode != MountMode::Manual {
            return Err(invalid(
                "tasks.mount_mode",
                format!("{path}: LLM tasks admit models only through specifications"),
            ));
        }
        if task.fallback_llm
            && (!task.usecase || task.api_type != ApiType::Llm || path == AICC_FALLBACK_LLM)
        {
            return Err(invalid(
                "tasks.fallback_llm",
                format!("{path}: only LLM usecases other than {AICC_FALLBACK_LLM} fall back to it"),
            ));
        }
        if task.essential && (!task.usecase || path == AICC_FALLBACK_LLM) {
            return Err(invalid(
                "tasks.essential",
                format!("{path}: only usecases other than {AICC_FALLBACK_LLM} are essential"),
            ));
        }
        if task.web_search && task.api_type != ApiType::Llm {
            return Err(invalid(
                "tasks.web_search",
                format!("{path}: only LLM tasks offer web search"),
            ));
        }
        if task
            .tier
            .as_deref()
            .is_some_and(|tier| !valid_segment(tier))
        {
            return Err(invalid("tasks.tier", format!("{path}: invalid tier")));
        }
        if tasks.insert(path, task).is_some() {
            return Err(invalid("tasks.path", format!("duplicate task {path}")));
        }
    }
    if catalog.tasks.iter().any(|task| task.fallback_llm)
        && !tasks
            .get(AICC_FALLBACK_LLM)
            .is_some_and(|task| task.usecase && task.api_type == ApiType::Llm)
    {
        return Err(invalid(
            "tasks.fallback_llm",
            format!("the fallback LLM edge needs the LLM usecase {AICC_FALLBACK_LLM}"),
        ));
    }

    let mut task_references = BTreeMap::<String, Vec<&str>>::new();
    for (path, node) in flatten(&catalog.overlay.logical_tree) {
        if !valid_path(&path) {
            return Err(invalid(
                "overlay.logical_tree",
                format!("invalid path `{path}`: one segment per level"),
            ));
        }
        let Some(items) = &node.items else {
            if node.children.is_empty() {
                return Err(invalid(
                    "overlay.logical_tree",
                    format!("{path} sets nothing"),
                ));
            }
            continue;
        };
        if !tasks.contains_key(path.as_str()) {
            return Err(invalid(
                "overlay.logical_tree",
                format!("{path}: only tasks have items"),
            ));
        }
        if path == "llm" {
            return Err(invalid(
                "overlay.logical_tree",
                "llm is a namespace and has no items".into(),
            ));
        }
        let mut names = BTreeSet::new();
        for item in items {
            let at = format!("{path} item {}", item.name);
            if !valid_segment(&item.name) || !names.insert(item.name.as_str()) {
                return Err(invalid(
                    "overlay.logical_tree.items.name",
                    format!("{at}: names are unique segments"),
                ));
            }
            if !valid_weight(item.weight) {
                return Err(invalid(
                    "overlay.logical_tree.items.weight",
                    format!("{at}: weights are finite and not negative"),
                ));
            }
            // `llm.<spec>:<effort>` uses that thinking preset of every
            // family of the specification instead of the one metadata binds.
            let (target, selector) = item
                .target
                .split_once(':')
                .map_or((item.target.as_str(), None), |(target, effort)| {
                    (target, Some(effort))
                });
            let specification = valid_path(target)
                && namespace(target) == "llm"
                && target.split('.').count() == 2
                && !tasks.contains_key(target);
            if let Some(effort) = selector {
                if !specification || Effort::parse(effort).is_none() {
                    return Err(invalid(
                        "overlay.logical_tree.items.target",
                        format!(
                            "{at}: a preset selector is a thinking effort after a specification llm.<spec>, got {}",
                            item.target
                        ),
                    ));
                }
            }
            let task = selector.is_none()
                && valid_path(target)
                && namespace(target) == namespace(&path)
                && namespace(target) != "llm"
                && target != path
                && tasks.contains_key(target);
            if !specification && !task {
                return Err(invalid(
                    "overlay.logical_tree.items.target",
                    format!(
                        "{at}: {target} is neither a specification llm.<spec>[:<effort>] nor a task of the {} namespace",
                        namespace(&path)
                    ),
                ));
            }
            if task {
                task_references
                    .entry(path.clone())
                    .or_default()
                    .push(target);
            }
        }
    }
    // A task refers to another task only inside its namespace (media
    // families); those references must not loop.
    fn visit<'a>(
        path: &'a str,
        references: &'a BTreeMap<String, Vec<&'a str>>,
        visiting: &mut BTreeSet<&'a str>,
        done: &mut BTreeSet<&'a str>,
    ) -> Option<&'a str> {
        if done.contains(path) {
            return None;
        }
        if !visiting.insert(path) {
            return Some(path);
        }
        for target in references.get(path).into_iter().flatten() {
            if let Some(looped) = visit(target, references, visiting, done) {
                return Some(looped);
            }
        }
        visiting.remove(path);
        done.insert(path);
        None
    }
    let (mut visiting, mut done) = (BTreeSet::new(), BTreeSet::new());
    for path in task_references.keys() {
        if let Some(looped) = visit(path, &task_references, &mut visiting, &mut done) {
            return Err(invalid(
                "overlay.logical_tree",
                format!("references loop through {looped}"),
            ));
        }
    }

    for (field, weights) in [
        (
            "overlay.global_exact_model_weights",
            &catalog.overlay.global_exact_model_weights,
        ),
        (
            "overlay.provider_weights",
            &catalog.overlay.provider_weights,
        ),
    ] {
        if let Some((name, _)) = weights
            .iter()
            .find(|(name, weight)| name.trim().is_empty() || !valid_weight(**weight))
        {
            return Err(invalid(
                field,
                format!("`{name}`: weights are finite and not negative"),
            ));
        }
    }
    Ok(())
}

/// Task paths must not be specification or family paths of the Model
/// Drivers next to them: the registry would have to refuse the snapshot.
pub(super) fn validate_logical_tree_names(
    catalog: &LogicalTreeCatalog,
    model_drivers: &BTreeMap<String, CompiledModelDriverCatalog>,
) -> Result<(), CatalogBuildError> {
    let mut names = BTreeMap::new();
    let mut families = BTreeSet::new();
    for (driver, compiled) in model_drivers {
        for spec in &compiled.document.specs {
            names.insert(
                format!("llm.{}", spec.id),
                format!("{driver} spec {}", spec.id),
            );
        }
        for (id, model) in &compiled.llm_models {
            names.insert(
                model.family.clone(),
                format!("the family of {driver} model {id}"),
            );
            families.insert(model.family.clone());
        }
    }
    // Items reach models through specifications only: a family (with or
    // without a preset) would pin one model version in the default tree.
    for (path, node) in flatten(&catalog.overlay.logical_tree) {
        for item in node.items.iter().flatten() {
            let target = item.target.split(':').next().unwrap_or(&item.target);
            if families.contains(target) {
                return Err(CatalogBuildError::InvalidValue {
                    owner: format!("logical tree {}", catalog.catalog_id),
                    field: "overlay.logical_tree.items.target",
                    reason: format!(
                        "{path} item {}: {} is a model family, not a specification",
                        item.name, item.target
                    ),
                });
            }
        }
    }
    for task in &catalog.tasks {
        if let Some(owner) = names.get(&task.path) {
            return Err(CatalogBuildError::InvalidValue {
                owner: format!("logical tree {}", catalog.catalog_id),
                field: "tasks.path",
                reason: format!("task {} conflicts with {owner}", task.path),
            });
        }
    }
    Ok(())
}

impl LogicalTask {
    pub(crate) fn definition(&self) -> LogicalModelDefinition {
        LogicalModelDefinition {
            path: self.path.clone(),
            api_type: self.api_type,
            min_line: self.min_line.clone(),
            // Web search is offered only by the LLM tasks that say so.
            disable_line: ModelDisable {
                web_search: self.api_type == ApiType::Llm && !self.web_search,
                ..ModelDisable::default()
            },
            default_options: BTreeMap::new(),
            mount_mode: self.mount_mode,
            scheduler_profile: self.scheduler_profile.clone(),
            route_policy: AiccPolicyConfig::default(),
            user_visible_tier: self.tier.clone(),
            usecase: self.usecase,
            fallback_llm: self.fallback_llm,
            essential: self.essential,
        }
    }
}

impl LogicalTreeOverlay {
    /// The factory layer of the registry.
    pub(crate) fn route_overlay(&self) -> AiccRouteOverlay {
        fn node(overlay: &LogicalTreeNode) -> AiccLogicalNodeOverlay {
            AiccLogicalNodeOverlay {
                children: overlay
                    .children
                    .iter()
                    .map(|(segment, child)| (segment.clone(), node(child)))
                    .collect(),
                items: overlay.items.as_ref().map(|items| {
                    items
                        .iter()
                        .map(|item| LogicalItem::new(&item.name, &item.target, item.weight))
                        .collect()
                }),
                ..AiccLogicalNodeOverlay::default()
            }
        }
        AiccRouteOverlay {
            logical_tree: self
                .logical_tree
                .iter()
                .map(|(segment, child)| (segment.clone(), node(child)))
                .collect(),
            global_exact_model_weights: self.global_exact_model_weights.clone(),
            provider_weights: self.provider_weights.clone(),
            ..AiccRouteOverlay::default()
        }
    }
}
