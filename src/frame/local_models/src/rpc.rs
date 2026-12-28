//! The management methods of §4.10 (`POST /kapi/local-models`).

use crate::control::SpecView;
use crate::feed::ModelAppEntry;
use crate::service::{derive_state, served_name_of, LmError, LocalModels, Snapshot};
use buckyos_api::{
    deploy_options, engine_desc, engines_for, estimate_need_mb, fit_class, model_unsupported_features, AppId, Availability,
    DeployVariant, LmCatalogEntry, LmCatalogResult, LmDeployOption, LmDeployOptionsRequest, LmDeployOptionsResult,
    LmDeployPrepareRequest, LmDeployPrepareResult, LmDeviceSetRequest, LmEngineListResult, LmEngineProtocolView, LmEngineSelectRequest,
    LmDeployState, LmDeployView, LmEngineView, LmHardwareResult, LmModelEntry, LmModelListResult, LmModelRef,
    LmModelSetRequest, LmModelSetResult, LmModelSettingsView, LmModelState, LmNodeEngines, LmNodeFit, LmNodeHardware,
    LmNodeQuery, LmWaitInfo, LoadPolicy, ModelCatalogRef, ModelEntrySettings, ModelFailure, ModelMode,
    ModelNodeReport, ModelNodeState, PoolKind, BACKEND_CPU, BACKEND_CUDA,
    BACKEND_METAL, BACKEND_ROCM, BACKEND_VULKAN, DEVICE_AUTO, ENGINES, LOCAL_MODELS_AICC_INSTANCE,
    MODEL_IDLE_EXIT_MIN_SECS, POOL_MEM,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

impl LocalModels {
    async fn fresh(&self) -> Result<Arc<Snapshot>, LmError> {
        Ok(self.snapshot(Duration::ZERO).await?)
    }

    async fn nodes_for(&self, query: &LmNodeQuery) -> Result<Vec<String>, LmError> {
        let nodes = self.cp.model_nodes().await?;
        match &query.node_id {
            Some(node) if nodes.contains(node) => Ok(vec![node.clone()]),
            Some(node) => Err(LmError::NotFound(format!("{node} is not an OOD or server node"))),
            None => Ok(nodes),
        }
    }

    /// Settings of a node are written only on the node this service runs on (model Apps go nowhere else).
    fn own_node(&self, node_id: &str) -> Result<String, LmError> {
        if node_id == self.config.node_id {
            Ok(node_id.to_string())
        } else {
            Err(LmError::Invalid(format!("local models run only on {}, not on {node_id}", self.config.node_id)))
        }
    }

    async fn node_hardware(&self, node: &str) -> Result<LmNodeHardware, LmError> {
        let settings = if node == self.config.node_id {
            self.ensure_node_settings(node).await?
        } else {
            self.cp.runtime_settings(node).await?.unwrap_or_default()
        };
        let status = self.cp.runtime_status(node).await?;
        Ok(LmNodeHardware { node_id: node.to_string(), status, settings })
    }

    pub async fn hardware_get(&self, query: LmNodeQuery) -> Result<LmHardwareResult, LmError> {
        let mut nodes = Vec::new();
        for node in self.nodes_for(&query).await? {
            nodes.push(self.node_hardware(&node).await?);
        }
        Ok(LmHardwareResult { nodes, model_node: self.config.node_id.clone() })
    }

    pub async fn engine_list(&self, query: LmNodeQuery) -> Result<LmEngineListResult, LmError> {
        let mut nodes = Vec::new();
        for node in self.nodes_for(&query).await? {
            let status = self.cp.runtime_status(&node).await?;
            let engines = ENGINES
                .iter()
                .filter(|e| match &status {
                    Some(s) if e.test_only => s.engines.contains_key(e.id),
                    Some(s) => e.builds_for(&s.platform).next().is_some(),
                    None => !e.test_only,
                })
                .map(|e| LmEngineView {
                    id: e.id.to_string(),
                    display_name: e.display_name.to_string(),
                    version: e.version.to_string(),
                    formats: e.formats.iter().map(|f| f.to_string()).collect(),
                    protocols: e
                        .protocols
                        .iter()
                        .map(|p| LmEngineProtocolView {
                            client: p.client.to_string(),
                            api_type: p.api_type.to_string(),
                            path: p.path.to_string(),
                            mode: p.mode,
                        })
                        .collect(),
                    node: status.as_ref().and_then(|s| s.engines.get(e.id).cloned()),
                })
                .collect();
            nodes.push(LmNodeEngines { node_id: node, engines });
        }
        Ok(LmEngineListResult { nodes })
    }

    pub async fn engine_select(&self, req: LmEngineSelectRequest) -> Result<LmNodeHardware, LmError> {
        let node = self.own_node(&req.node_id)?;
        if engine_desc(&req.engine).is_none() {
            return Err(LmError::Invalid(format!("unknown engine `{}`", req.engine)));
        }
        let known = [DEVICE_AUTO, BACKEND_CUDA, BACKEND_ROCM, BACKEND_VULKAN, BACKEND_METAL, BACKEND_CPU];
        if let Some(backend) = &req.backend {
            if !known.contains(&backend.as_str()) {
                return Err(LmError::Invalid(format!("unknown backend `{backend}`")));
            }
        }
        let mut settings = self.ensure_node_settings(&node).await?;
        match req.backend.as_deref() {
            Some(DEVICE_AUTO) => {
                settings.backends.remove(&req.engine);
            }
            Some(backend) => {
                settings.backends.insert(req.engine.clone(), backend.to_string());
            }
            None => {}
        }
        if req.detect {
            settings.detect_seq += 1;
            settings.detect_engine = Some(req.engine.clone());
        }
        self.cp.put_runtime_settings(&node, &settings, false).await?;
        self.node_hardware(&node).await
    }

    pub async fn device_set(&self, req: LmDeviceSetRequest) -> Result<LmNodeHardware, LmError> {
        let node = self.own_node(&req.node_id)?;
        let mut settings = self.ensure_node_settings(&node).await?;
        if let Some(pool) = &req.pool {
            if let Some(status) = self.cp.runtime_status(&node).await? {
                if !status.pools.iter().any(|p| &p.name == pool) {
                    return Err(LmError::Invalid(format!("{node} has no pool `{pool}`")));
                }
            }
            match req.limit_mb {
                Some(limit) => settings.pool_limits_mb.insert(pool.clone(), limit),
                None => settings.pool_limits_mb.remove(pool),
            };
        } else if req.limit_mb.is_some() {
            return Err(LmError::Invalid("limit_mb needs a pool".to_string()));
        }
        if let Some(enabled) = req.enabled {
            settings.enabled = enabled;
        }
        self.cp.put_runtime_settings(&node, &settings, false).await?;
        self.node_hardware(&node).await
    }

    /// Deploy options of every variant of `catalog` (§4.8).
    fn options_for(snap: &Snapshot, catalog: &ModelCatalogRef, entries: &[ModelAppEntry]) -> Vec<LmDeployOption> {
        let mut models = BTreeMap::new();
        let mut variants = Vec::new();
        for e in entries.iter().filter(|e| e.model.catalog == *catalog) {
            let app_did = e.app_did.to_string();
            models.insert(app_did.clone(), &e.model);
            variants.push(DeployVariant {
                app_did,
                app_id: AppId::from_app_did(&e.app_did).map(|a| a.as_str().to_string()).unwrap_or_default(),
                variant: e.model.variant.clone(),
                format: e.model.format.clone(),
                mode: e.model.mode,
                size_bytes: e.size_bytes,
                need_mb: estimate_need_mb(e.model.mem_mb.as_ref(), e.size_bytes, e.model.defaults.ctx_size),
            });
        }
        let mut options = deploy_options(&variants, &snap.deploy_nodes(), snap.reports_engine(buckyos_api::ENGINE_TEST));
        for option in &mut options {
            if let (Some(m), Some(engine)) = (models.get(&option.app_did), engine_desc(&option.engine)) {
                option.unsupported_features = model_unsupported_features(engine, &m.format, m.mode, &m.files);
            }
        }
        options
    }

    pub async fn deploy_options(&self, req: LmDeployOptionsRequest) -> Result<LmDeployOptionsResult, LmError> {
        let snap = self.fresh().await?;
        let (_, entries) = self.catalog.entries();
        Ok(LmDeployOptionsResult { options: Self::options_for(&snap, &req.catalog, &entries) })
    }

    /// Remembers the engine for a model App not installed yet; filling its spec uses it.
    pub async fn deploy_prepare(&self, req: LmDeployPrepareRequest) -> Result<LmDeployPrepareResult, LmError> {
        let snap = self.fresh().await?;
        let (_, entries) = self.catalog.entries();
        let entry = entries
            .iter()
            .find(|e| e.app_did.to_string() == req.app_did)
            .ok_or_else(|| LmError::NotFound(format!("{} is not in the local-models catalog", req.app_did)))?;
        let desc = engine_desc(&req.engine).ok_or_else(|| LmError::Invalid(format!("unknown engine `{}`", req.engine)))?;
        if desc.test_only && !snap.reports_engine(desc.id) {
            return Err(LmError::Invalid(format!("engine `{}` is not installed on any node", req.engine)));
        }
        if !desc.serves(&entry.model.format, entry.model.mode) {
            return Err(LmError::Invalid(format!(
                "{} cannot run {} (`{}` format, {:?})",
                desc.display_name, req.app_did, entry.model.format, entry.model.mode
            )));
        }
        let app_id = AppId::from_app_did(&entry.app_did)
            .map(|a| a.as_str().to_string())
            .map_err(|e| LmError::Invalid(format!("{}: {e}", req.app_did)))?;
        let key = app_id.clone();
        let engine = req.engine.clone();
        self.update_settings(move |s| {
            s.models.entry(key).or_insert_with(ModelEntrySettings::default).engine = Some(engine);
        })
        .await?;
        log::info!("{app_id}: will run on {}", req.engine);
        Ok(LmDeployPrepareResult { app_did: req.app_did, app_id, engine: req.engine })
    }

    pub async fn catalog_list(&self) -> Result<LmCatalogResult, LmError> {
        let snap = self.fresh().await?;
        let (feed_generation, entries) = self.catalog.entries();
        let served = snap.served();
        let mut options: BTreeMap<String, Vec<LmDeployOption>> = BTreeMap::new();
        let mut catalogs: Vec<&ModelCatalogRef> = Vec::new();
        for entry in &entries {
            if !catalogs.contains(&&entry.model.catalog) {
                catalogs.push(&entry.model.catalog);
                for option in Self::options_for(&snap, &entry.model.catalog, &entries) {
                    options.entry(option.app_did.clone()).or_default().push(option);
                }
            }
        }
        let mut items = Vec::new();
        for entry in &entries {
            let app_did = entry.app_did.to_string();
            let app_id = AppId::from_app_did(&entry.app_did).map(|a| a.as_str().to_string()).unwrap_or_default();
            let info = &entry.model;
            let need_mb = estimate_need_mb(info.mem_mb.as_ref(), entry.size_bytes, info.defaults.ctx_size);
            let fits = snap
                .statuses
                .iter()
                .filter(|(node, _)| snap.usable.contains(*node))
                .map(|(node, status)| LmNodeFit {
                    node_id: node.clone(),
                    fit: fit_class(&buckyos_api::pool_caps(status), need_mb, DEVICE_AUTO),
                    need_mb,
                })
                .collect();
            let installed_app_instances: Vec<String> =
                snap.specs.iter().filter(|s| s.app_did == app_did).map(SpecView::app_instance_id).collect();
            let sibling_installed = served
                .iter()
                .find(|s| s.app_did != app_did && s.model.as_ref().is_some_and(|m| m.catalog.id == info.catalog.id))
                .map(|s| s.app_id.clone());
            items.push(LmCatalogEntry {
                options: options.remove(&app_did).unwrap_or_default(),
                app_did,
                app_id,
                show_name: entry.app_doc.show_name.clone(),
                version: entry.app_doc.version.clone(),
                catalog: info.catalog.clone(),
                variant: info.variant.clone(),
                format: info.format.clone(),
                mode: info.mode,
                defaults: Some(info.defaults),
                size_bytes: entry.size_bytes,
                license: info.license.clone(),
                engines: engines_for(&info.format, info.mode, true)
                    .into_iter()
                    .filter(|e| !e.test_only || snap.reports_engine(e.id))
                    .map(|e| e.id.to_string())
                    .collect(),
                fits,
                installed_app_instances,
                sibling_installed,
                origin: entry.origin.clone(),
            });
        }
        Ok(LmCatalogResult { items, feed_generation })
    }

    pub(crate) async fn model_entry(&self, snap: &Snapshot, spec: &SpecView) -> LmModelEntry {
        let now = self.clock.now();
        let served = snap.served_app(&spec.app_id);
        let is_served = served.is_some_and(|s| s.key == spec.key);
        let shadowed = served.is_some() && !is_served;
        let section = spec.model.as_ref().or(served.and_then(|s| s.model.as_ref()));
        let meta = match &spec.pkg_objid {
            Some(pkg) => self.package_meta(pkg).await.ok(),
            None => None,
        };
        let inst = if is_served { snap.instance(spec) } else { None };
        let report = if is_served { snap.reports.get(&spec.app_id) } else { None };
        let (state, rt_reason, in_flight, last_used_at) = {
            let st = self.state.lock().unwrap();
            let rt = if is_served { st.models.get(&spec.app_id) } else { None };
            let state = if is_served { derive_state(spec, inst, rt) } else { LmModelState::Stopped };
            let fill_error = if section.is_none() { st.fill_errors.get(&spec.app_id).cloned() } else { None };
            let failed = if section.is_none() && fill_error.is_some() { LmModelState::Failed } else { state };
            let reason = rt.and_then(|r| r.last_error.clone()).or(fill_error);
            (failed, reason, rt.map(|r| r.in_flight).unwrap_or(0), rt.and_then(|r| r.last_used_at))
        };
        let reason = if shadowed {
            Some(format!("the same App is already served from {}", served.map(SpecView::app_instance_id).unwrap_or_default()))
        } else {
            rt_reason.or_else(|| (state == LmModelState::Failed).then(|| report.and_then(|r| r.reason.clone())).flatten())
        };
        let waiting = (state == LmModelState::Waiting).then(|| {
            let est = self.estimate(snap, spec, now);
            LmWaitInfo {
                blockers: est.blockers,
                eta_at: match est.availability {
                    Availability::Now => Some(now),
                    Availability::At(t) => Some(t),
                    Availability::Never => None,
                },
            }
        });
        let deploy = report.zip(inst).and_then(|(r, i)| deploy_view(r, &i.node_id));
        let served_name = section.map(|m| m.served_name.clone()).unwrap_or_default();
        let entry_settings = {
            let s = self.settings();
            s.models.get(&spec.app_id).cloned().unwrap_or_default()
        };
        LmModelEntry {
            app_id: spec.app_id.clone(),
            app_instance_id: spec.app_instance_id(),
            owner_user_id: spec.owner_user_id.clone(),
            app_did: spec.app_did.clone(),
            show_name: spec.show_name.clone(),
            exact_model: if served_name.is_empty() {
                String::new()
            } else {
                format!("{served_name}@{LOCAL_MODELS_AICC_INSTANCE}")
            },
            served_name,
            catalog: section
                .map(|m| m.catalog.clone())
                .or_else(|| meta.as_ref().map(|m| m.info.catalog.clone()))
                .unwrap_or_else(ModelCatalogRef::default),
            variant: section
                .map(|m| m.variant.clone())
                .or_else(|| meta.as_ref().map(|m| m.info.variant.clone()))
                .unwrap_or_default(),
            mode: section.map(|m| m.mode).or_else(|| meta.as_ref().map(|m| m.info.mode)).unwrap_or(ModelMode::Chat),
            size_bytes: meta.as_ref().map(|m| m.size_bytes).unwrap_or(0),
            mem_mb: meta.as_ref().and_then(|m| m.info.mem_mb),
            unsupported_features: section
                .and_then(|m| engine_desc(&m.engine).map(|e| model_unsupported_features(e, &m.format, m.mode, &m.files)))
                .unwrap_or_default(),
            state,
            reason,
            node_id: inst.map(|i| i.node_id.clone()),
            backend: report.and_then(|r| r.backend.clone()),
            reservations: inst.and_then(|i| i.alloc.as_ref()).map(|a| a.reservations.clone()).unwrap_or_default(),
            need_mb: section.map(|m| m.need_mb).unwrap_or(0),
            measured_mb: report.and_then(|r| r.measured_mb),
            last_used_at,
            in_flight,
            settings: LmModelSettingsView {
                engine: section.map(|m| m.engine.clone()).unwrap_or_default(),
                device: section.map(|m| m.device.clone()).unwrap_or_else(|| DEVICE_AUTO.to_string()),
                ctx_size: section.map(|m| m.ctx_size).unwrap_or(0),
                parallel: section.map(|m| m.parallel).unwrap_or(0),
                idle_exit_secs: entry_settings.idle_exit_secs.unwrap_or(self.settings().defaults.idle_exit_secs),
                load_policy: entry_settings.load_policy,
            },
            waiting,
            shadowed,
            deploy,
        }
    }

    pub async fn model_list(&self) -> Result<LmModelListResult, LmError> {
        let snap = self.snapshot(self.config.poll).await?;
        let mut specs: Vec<&SpecView> = snap.specs.iter().collect();
        specs.sort_by(|a, b| a.app_id.cmp(&b.app_id).then(a.installed_at.cmp(&b.installed_at)));
        let mut models = Vec::new();
        for spec in specs {
            models.push(self.model_entry(&snap, spec).await);
        }
        Ok(LmModelListResult { models })
    }

    async fn served_entry(&self, app_id: &str) -> Result<Option<LmModelEntry>, LmError> {
        let snap = self.fresh().await?;
        Ok(match snap.served_app(app_id) {
            Some(spec) => Some(self.model_entry(&snap, spec).await),
            None => None,
        })
    }

    fn valid_device(snap: &Snapshot, device: &str) -> bool {
        device == DEVICE_AUTO
            || device == POOL_MEM
            || device == BACKEND_CPU
            || snap.statuses.values().any(|s| s.pools.iter().any(|p| p.kind == PoolKind::Gpu && p.name == device))
    }

    pub async fn model_set(self: &Arc<Self>, req: LmModelSetRequest) -> Result<LmModelSetResult, LmError> {
        let snap = self.fresh().await?;
        let spec = snap
            .served_app(&req.app_id)
            .ok_or_else(|| LmError::NotFound(format!("{} is not an installed model App", req.app_id)))?;
        let section = spec.model.as_ref().unwrap();
        let name = section.served_name.clone();
        if let Some(idle) = req.idle_exit_secs {
            if idle < MODEL_IDLE_EXIT_MIN_SECS {
                return Err(LmError::Invalid(format!("idle_exit_secs must be at least {MODEL_IDLE_EXIT_MIN_SECS}")));
            }
        }
        if let Some(engine) = req.engine.as_deref().filter(|e| *e != section.engine) {
            let desc = engine_desc(engine).ok_or_else(|| LmError::Invalid(format!("unknown engine `{engine}`")))?;
            if desc.test_only && !snap.reports_engine(engine) {
                return Err(LmError::Invalid(format!("engine `{engine}` is not installed on any node")));
            }
            if desc.reads_format(&section.format) && !desc.serves(&section.format, section.mode) {
                return Err(LmError::Invalid(format!("{} has no {:?} protocol", desc.display_name, section.mode)));
            }
            if !desc.reads_format(&section.format) {
                return Ok(LmModelSetResult {
                    ok: false,
                    needs_format: Some(desc.formats.iter().map(|f| f.to_string()).collect()),
                    model: Some(self.model_entry(&snap, spec).await),
                });
            }
        }
        if let Some(device) = &req.device {
            if !Self::valid_device(&snap, device) {
                return Err(LmError::Invalid(format!("unknown device `{device}`")));
            }
        }
        if req.ctx_size == Some(0) || req.parallel == Some(0) {
            return Err(LmError::Invalid("ctx_size and parallel must be positive".to_string()));
        }
        let meta = match &spec.pkg_objid {
            Some(pkg) => Some(self.package_meta(pkg).await?),
            None => None,
        };

        let engine_changed = req.engine.as_ref().is_some_and(|e| *e != section.engine);
        let context_changed = req.ctx_size.is_some_and(|c| c != section.ctx_size);
        let inventory_changed = engine_changed || context_changed || req.parallel.is_some_and(|p| p != section.parallel);
        if inventory_changed || req.device.as_ref().is_some_and(|d| *d != section.device) {
            let keep = self.load_policy(&spec.app_id) == LoadPolicy::KeepLoaded;
            let unloaded = std::sync::atomic::AtomicBool::new(false);
            self.edit_spec(&spec.key, |current, state, model| {
                if let Some(engine) = &req.engine {
                    model.engine = engine.clone();
                }
                if let Some(device) = &req.device {
                    model.device = device.clone();
                }
                if let Some(parallel) = req.parallel {
                    model.parallel = parallel;
                }
                if let Some(ctx) = req.ctx_size {
                    model.ctx_size = ctx;
                }
                if engine_changed || context_changed {
                    if let Some(meta) = &meta {
                        model.need_mb = meta.need_mb(model.ctx_size);
                        model.need_host_mb = 0;
                    }
                }
                // The engine runs with the settings it was started with: a loaded model is unloaded.
                if current.running {
                    *state = Some(false);
                    unloaded.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                true
            })
            .await?;
            if unloaded.into_inner() {
                log::info!("{name}: run settings changed, unloading it");
                let mut st = self.state.lock().unwrap();
                let rt = st.models.entry(spec.app_id.clone()).or_default();
                rt.manual = false;
                rt.reload_after_stop = keep;
            }
        }

        let policy_before = self.load_policy(&spec.app_id);
        if req.idle_exit_secs.is_some() || req.load_policy.is_some() {
            let app_id = spec.app_id.clone();
            self.update_settings(|s| {
                let entry = s.models.entry(app_id).or_insert_with(ModelEntrySettings::default);
                if let Some(idle) = req.idle_exit_secs {
                    entry.idle_exit_secs = Some(idle);
                }
                if let Some(policy) = req.load_policy {
                    entry.load_policy = policy;
                }
            })
            .await?;
        }
        match req.load_policy {
            Some(LoadPolicy::KeepLoaded) if policy_before != LoadPolicy::KeepLoaded => {
                let snap = self.fresh().await?;
                if let Some(spec) = snap.served_app(&req.app_id) {
                    if !spec.running {
                        self.request_load(&spec.key, &spec.app_id, true).await?;
                    }
                }
            }
            Some(LoadPolicy::OnDemand) if policy_before == LoadPolicy::KeepLoaded => {
                let now = self.clock.now();
                let mut st = self.state.lock().unwrap();
                let rt = st.models.entry(req.app_id.clone()).or_default();
                rt.manual = false;
                rt.reload_after_stop = false;
                rt.idle_since = Some(now);
            }
            _ => {}
        }

        let snap = self.fresh().await?;
        if inventory_changed {
            self.check_inventory(&snap);
        }
        let model = match snap.served_app(&req.app_id) {
            Some(spec) => Some(self.model_entry(&snap, spec).await),
            None => None,
        };
        Ok(LmModelSetResult { ok: true, needs_format: None, model })
    }

    pub async fn model_load(self: &Arc<Self>, req: LmModelRef) -> Result<Option<LmModelEntry>, LmError> {
        let snap = self.fresh().await?;
        let spec = snap
            .served_app(&req.app_id)
            .ok_or_else(|| LmError::NotFound(format!("{} is not an installed model App", req.app_id)))?;
        let now = self.clock.now();
        if !spec.running {
            let est = self.estimate(&snap, spec, now);
            if est.availability == Availability::Never {
                return Err(LmError::Unavailable(self.describe_wait(spec, &est, now)));
            }
            self.request_load(&spec.key, &spec.app_id, true).await?;
        } else {
            let mut st = self.state.lock().unwrap();
            let rt = st.models.entry(spec.app_id.clone()).or_default();
            rt.manual = true;
            rt.idle_since = Some(now);
        }
        log::info!("{}: loaded by an administrator", served_name_of(spec));
        self.served_entry(&req.app_id).await
    }

    pub async fn model_unload(&self, req: LmModelRef) -> Result<Option<LmModelEntry>, LmError> {
        let snap = self.fresh().await?;
        let spec = snap
            .served_app(&req.app_id)
            .ok_or_else(|| LmError::NotFound(format!("{} is not an installed model App", req.app_id)))?;
        {
            let mut st = self.state.lock().unwrap();
            let rt = st.models.entry(spec.app_id.clone()).or_default();
            rt.manual = false;
            rt.reload_after_stop = false;
            // A keep_loaded model that failed is not asked for again when its backoff ends.
            rt.backoff_until = 0;
        }
        self.write_running(&spec.key, false).await?;
        log::info!("{}: unloaded by an administrator", served_name_of(spec));
        self.served_entry(&req.app_id).await
    }
}

/// The node's deploy of a model while it is under way, or after it failed.
fn deploy_view(report: &ModelNodeReport, node_id: &str) -> Option<LmDeployView> {
    let (state, progress, reason) = match (report.state, report.failure) {
        (ModelNodeState::Deploying, _) => (LmDeployState::Deploying, report.deploying.clone(), None),
        (ModelNodeState::Failed, Some(ModelFailure::Deploy)) => (LmDeployState::Failed, None, report.reason.clone()),
        _ => return None,
    };
    Some(LmDeployView { node_id: node_id.to_string(), state, progress, reason })
}
