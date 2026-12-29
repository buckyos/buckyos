use super::*;

/// A refused call asks the configured address again at most this often;
/// calls in between share the answer.
const UPSTREAM_RECHECK_INTERVAL: Duration = Duration::from_secs(60);

/// What a call refused for Credit or its session learns from asking the
/// configured address again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum UpstreamRecheck {
    /// Another AICC serves this Zone now; the instance was refreshed.
    Moved,
    /// The SN is opening or moving this Zone's AICC access.
    NotReady(SnProviderState),
    /// The address the call used still serves, or the SN did not say.
    Unchanged,
}

pub(super) struct ProviderRuntime {
    config: Arc<ProviderInstanceConfig>,
    profile: Arc<ProviderProfile>,
    discovery: Arc<dyn ProviderDiscovery>,
    credential_resolver: Arc<dyn CredentialResolver>,
    catalog: Arc<RwLock<Arc<CatalogSnapshot>>>,
    codecs: Arc<CodecRegistry>,
    store: Arc<dyn ProviderInventoryStore>,
    registry: Arc<RwLock<Arc<ProviderRegistry>>>,
    refresh_events: broadcast::Sender<ProviderRefreshEvent>,
    generation: u64,
    current_generation: Arc<AtomicU64>,
    current_candidate_seq: AtomicU64,
    commit_gate: RwLock<()>,
    refresh_lock: Mutex<()>,
    inventory: RwLock<Arc<ProviderInventorySnapshot>>,
    last_discovery: RwLock<Option<ProviderDiscoverySnapshot>>,
    pub(super) upstream_status: std::sync::RwLock<Option<SnProviderProfileResp>>,
    upstream_recheck: Mutex<Option<(tokio::time::Instant, UpstreamProfile)>>,
    pub(super) health: RwLock<ProviderHealth>,
    stopped: AtomicBool,
    stop_tx: watch::Sender<bool>,
    pub(super) task: Mutex<Option<JoinHandle<()>>>,
    stop_lock: Mutex<()>,
}

impl ProviderRuntime {
    /// The instance credential, for calls to `upstream` when the instance is
    /// served at another address than the configured one.
    pub(super) async fn resolve_credential(
        &self,
        upstream: Option<&str>,
    ) -> ProviderResult<ResolvedCredential> {
        let descriptor = self.profile.credential_for(self.config.credential_kind)?;
        self.resolve_descriptor(descriptor, upstream).await
    }

    async fn resolve_descriptor(
        &self,
        descriptor: &CredentialDescriptor,
        upstream: Option<&str>,
    ) -> ProviderResult<ResolvedCredential> {
        match upstream {
            Some(base_url) => {
                self.credential_resolver
                    .resolve_at(descriptor, &self.config.credential, base_url)
                    .await
            }
            None => {
                self.credential_resolver
                    .resolve(descriptor, &self.config.credential)
                    .await
            }
        }
    }

    pub(super) async fn credential_rejected(&self) -> bool {
        self.credential_resolver
            .invalidate(&self.config.credential)
            .await
    }

    pub(super) async fn resolve_client_credential(
        &self,
        protocol_adapter_id: &str,
        upstream: Option<&str>,
    ) -> ProviderResult<ResolvedCredential> {
        let descriptor = self.profile.credential_for_client(
            protocol_adapter_id,
            self.config.credential_kind,
            &self.codecs,
        )?;
        self.resolve_descriptor(&descriptor, upstream).await
    }

    /// Asks the configured address and keeps what it said about this Zone.
    async fn ask_upstream(&self) -> UpstreamProfile {
        let profile = self.discovery.upstream_profile(&self.config.base_url).await;
        let status = match &profile {
            UpstreamProfile::Ready(answer) | UpstreamProfile::NotReady(answer) => {
                Some(answer.clone())
            }
            UpstreamProfile::Direct => None,
            UpstreamProfile::SnTooOld | UpstreamProfile::Unavailable(_) => return profile,
        };
        if let Ok(mut current) = self.upstream_status.write() {
            *current = status;
        }
        profile
    }

    /// The address that serves this instance now, `None` for the configured
    /// one. An address that is not ready fails the refresh and leaves the
    /// current inventory and address as they are; one that does not answer
    /// goes on with the last address it gave.
    async fn resolve_upstream(&self) -> ProviderResult<Option<UpstreamBinding>> {
        let profile = self.ask_upstream().await;
        if let UpstreamProfile::Unavailable(detail) = &profile {
            let last = match self.inventory.read().await.upstream.clone() {
                Some(last) => Some(last),
                None => load_lkgs(self)
                    .await
                    .ok()
                    .flatten()
                    .and_then(|stored| stored.upstream.clone()),
            };
            if let Some(last) = last.filter(|last| last.asked == self.config.base_url) {
                log::warn!(
                    "provider {}: {detail}; going on with the last address {}",
                    self.config.provider_instance_name,
                    last.base_url
                );
                if let Ok(mut current) = self.upstream_status.write() {
                    current.get_or_insert_with(|| SnProviderProfileResp {
                        state: SnProviderState::Ready,
                        base_url: Some(last.base_url.clone()),
                        recharge_url: last.recharge_url.clone(),
                        manage_url: last.manage_url.clone(),
                        message: None,
                    });
                }
                return Ok(Some(last));
            }
        }
        Ok(profile.ready()?.map(|answer| UpstreamBinding {
            asked: self.config.base_url.clone(),
            base_url: answer.base_url.unwrap_or_default(),
            recharge_url: answer.recharge_url,
            manage_url: answer.manage_url,
        }))
    }

    /// A call to `used_base_url` was refused for Credit or its session.
    /// The configured address is asked again, at most once per
    /// `UPSTREAM_RECHECK_INTERVAL`; concurrent calls wait for the one answer.
    pub(super) async fn recheck_upstream(self: &Arc<Self>, used_base_url: &str) -> UpstreamRecheck {
        let mut last = self.upstream_recheck.lock().await;
        let recent = last
            .as_ref()
            .filter(|(at, _)| at.elapsed() < UPSTREAM_RECHECK_INTERVAL)
            .map(|(_, profile)| profile.clone());
        let profile = match recent {
            Some(profile) => profile,
            None => {
                let profile = self.ask_upstream().await;
                if let UpstreamProfile::Ready(answer) = &profile {
                    let committed = self.inventory.read().await.upstream.clone();
                    if committed.map(|upstream| upstream.base_url) != answer.base_url {
                        if let Err(error) = self
                            .refresh_once(true, ProviderRefreshTrigger::Manual, true)
                            .await
                        {
                            log::warn!(
                                "provider {}: refresh after its address changed failed: {error}",
                                self.config.provider_instance_name
                            );
                        }
                    }
                }
                *last = Some((tokio::time::Instant::now(), profile.clone()));
                profile
            }
        };
        match profile {
            UpstreamProfile::Ready(answer)
                if answer.base_url.as_deref().map(|url| url.trim_end_matches('/'))
                    != Some(used_base_url.trim_end_matches('/')) =>
            {
                UpstreamRecheck::Moved
            }
            UpstreamProfile::NotReady(answer)
                if matches!(
                    answer.state,
                    SnProviderState::Pending | SnProviderState::Switching
                ) =>
            {
                UpstreamRecheck::NotReady(answer.state)
            }
            _ => UpstreamRecheck::Unchanged,
        }
    }

    #[cfg(test)]
    pub(super) async fn age_upstream_recheck(&self, by: Duration) {
        if let Some((at, _)) = self.upstream_recheck.lock().await.as_mut() {
            *at = at.checked_sub(by).expect("the clock is older than the interval");
        }
    }

    pub(super) async fn quota_observation(&self) -> ProviderQuotaObservation {
        ProviderQuotaObservation {
            state: ProviderQuotaObservationState::Unsupported,
            remaining_request_units: None,
            remaining_cost: None,
            reset_at_ms: None,
            observed_at_ms: now_ms().unwrap_or(0),
            source: "unsupported".into(),
        }
    }

    async fn build_candidate(
        &self,
        reuse_discovery: bool,
    ) -> ProviderResult<ProviderInventoryCandidate> {
        if !self.is_current() {
            return Err(ProviderError::Stopped);
        }
        let candidate_seq = self.current_candidate_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let catalog = self.catalog.read().await.clone();
        let reused = if reuse_discovery {
            self.last_discovery.read().await.clone()
        } else {
            None
        };
        let (snapshot, upstream) = match reused {
            Some(snapshot) => (snapshot, self.inventory.read().await.upstream.clone()),
            None => {
                let upstream = self.resolve_upstream().await?;
                let base_url = upstream.as_ref().map(|upstream| upstream.base_url.as_str());
                let credential = self.resolve_credential(base_url).await?;
                let context = DiscoveryContext {
                    profile: &self.profile,
                    instance: &self.config,
                    credential: &credential,
                };
                let snapshot = match base_url {
                    Some(base_url) => self.discovery.discover_at(&context, base_url).await?,
                    None => self.discovery.discover(&context).await?,
                };
                *self.last_discovery.write().await = Some(snapshot.clone());
                (snapshot, upstream)
            }
        };
        let mut inventory = InventoryBuilder::build_with_matcher(
            &self.profile,
            &self.config,
            snapshot,
            &catalog,
            &self.codecs,
            Some(self.discovery.as_ref()),
        )?;
        inventory.upstream = upstream;
        Ok(ProviderInventoryCandidate {
            provider_instance_name: self.config.provider_instance_name.clone(),
            generation: self.generation,
            candidate_seq,
            catalog_revision_seq: catalog.target_revision_seq(),
            inventory: Arc::new(inventory),
        })
    }

    pub(super) async fn refresh_once(
        self: &Arc<Self>,
        force: bool,
        trigger: ProviderRefreshTrigger,
        publish: bool,
    ) -> ProviderResult<Arc<ProviderInventorySnapshot>> {
        let _refresh = self.refresh_lock.lock().await;
        let attempt_at_ms = now_ms()?;
        // Metadata reconciliation rebuilds from the Provider's last answer;
        // discovery itself only runs on the Provider's own timer.
        let reuse_discovery = matches!(trigger, ProviderRefreshTrigger::Reconciliation)
            && !self.discovery.discovers_locally()
            && self.last_discovery.read().await.is_some();
        let candidate = match self.build_candidate(reuse_discovery).await {
            Ok(built) => built,
            Err(error) => {
                if !reuse_discovery {
                    self.record_failure(attempt_at_ms, &error).await;
                }
                self.publish_refresh_event(
                    trigger,
                    ProviderRefreshOutcome::Failed {
                        kind: ProviderRefreshFailure::from_error(&error),
                    },
                );
                return Err(error);
            }
        };
        let current = self.inventory.read().await.clone();
        let unmatched_changed = current
            .unmatched_models
            .iter()
            .map(|m| (&m.provider_model_id, &m.reason))
            .collect::<Vec<_>>()
            != candidate
                .inventory
                .unmatched_models
                .iter()
                .map(|m| (&m.provider_model_id, &m.reason))
                .collect::<Vec<_>>();
        let changed = force
            || unmatched_changed
            || current.models != candidate.inventory.models
            || current.health != candidate.inventory.health
            || current.unavailable_presets != candidate.inventory.unavailable_presets
            || current.provider_model_list_fingerprint
                != candidate.inventory.provider_model_list_fingerprint
            || current.metadata_applied_seq != candidate.inventory.metadata_applied_seq
            || current.instance_rules_fingerprint != candidate.inventory.instance_rules_fingerprint
            || current.discovered_model_ids != candidate.inventory.discovered_model_ids
            || current.upstream != candidate.inventory.upstream;
        if changed {
            if let Err(error) = self.commit_candidate(&candidate, publish).await {
                if !reuse_discovery && !matches!(error, ProviderError::StaleCandidate) {
                    self.record_failure(attempt_at_ms, &error).await;
                }
                self.publish_refresh_event(
                    trigger,
                    ProviderRefreshOutcome::Failed {
                        kind: ProviderRefreshFailure::from_error(&error),
                    },
                );
                return Err(error);
            }
        }
        if changed {
            for model in &candidate.inventory.unmatched_models {
                if !current.unmatched_models.iter().any(|old| {
                    old.provider_model_id == model.provider_model_id && old.reason == model.reason
                }) {
                    log::warn!(
                        "provider {} model {} unmatched: {:?}",
                        self.config.provider_instance_name,
                        model.provider_model_id,
                        model.reason
                    );
                }
            }
        }
        if !reuse_discovery {
            self.record_success(attempt_at_ms, candidate.inventory.health)
                .await?;
        }
        let inventory = if changed {
            candidate.inventory.clone()
        } else {
            current
        };
        self.publish_refresh_event(
            trigger,
            ProviderRefreshOutcome::Committed {
                changed,
                inventory_revision: inventory.inventory_revision.clone(),
                metadata_applied_seq: inventory.metadata_applied_seq,
            },
        );
        Ok(inventory)
    }

    /// The new metadata changed nothing an inventory is built from (only
    /// the logical tree): the current inventory is marked as applied to it.
    async fn restamp(self: &Arc<Self>) -> ProviderResult<Arc<ProviderInventorySnapshot>> {
        let _refresh = self.refresh_lock.lock().await;
        let catalog = self.catalog.read().await.clone();
        let mut inventory = self.inventory.read().await.as_ref().clone();
        inventory.metadata_applied_seq = catalog.target_revision_seq();
        let candidate = ProviderInventoryCandidate {
            provider_instance_name: self.config.provider_instance_name.clone(),
            generation: self.generation,
            candidate_seq: self.current_candidate_seq.fetch_add(1, Ordering::AcqRel) + 1,
            catalog_revision_seq: catalog.target_revision_seq(),
            inventory: Arc::new(inventory),
        };
        self.commit_candidate(&candidate, true).await?;
        self.publish_refresh_event(
            ProviderRefreshTrigger::Reconciliation,
            ProviderRefreshOutcome::Committed {
                changed: true,
                inventory_revision: candidate.inventory.inventory_revision.clone(),
                metadata_applied_seq: candidate.inventory.metadata_applied_seq,
            },
        );
        Ok(candidate.inventory)
    }

    async fn commit_candidate(
        self: &Arc<Self>,
        candidate: &ProviderInventoryCandidate,
        publish: bool,
    ) -> ProviderResult<()> {
        let _gate = self.commit_gate.read().await;
        if !self.is_current() {
            return Err(ProviderError::Stopped);
        }
        let latest_catalog_revision = self.catalog.read().await.target_revision_seq();
        if candidate.provider_instance_name != self.config.provider_instance_name
            || candidate.generation != self.generation
            || candidate.candidate_seq != self.current_candidate_seq.load(Ordering::Acquire)
            || candidate.catalog_revision_seq != latest_catalog_revision
        {
            return Err(ProviderError::StaleCandidate);
        }
        let inventory = candidate.inventory.clone();
        let snapshot = serde_json::to_value(inventory.as_ref())
            .map_err(|error| ProviderError::Inventory(error.to_string()))?;
        let record = InventoryLkgsRecord::new(
            &inventory.provider_instance_name,
            &inventory.provider_profile_id,
            &inventory.protocol_adapter_id,
            &inventory.provider_model_list_fingerprint,
            inventory.metadata_applied_seq,
            inventory.inventory_revision.clone(),
            inventory.discovered_at_ms,
            snapshot,
            now_ms()?,
        )
        .map_err(|error| ProviderError::Storage(error.to_string()))?;
        self.store.commit(&record).await?;
        *self.inventory.write().await = inventory.clone();
        if publish {
            let executable = Arc::new(ExecutableProviderInstance {
                config: self.config.clone(),
                profile: self.profile.clone(),
                inventory,
                generation: self.generation,
                runtime: self.clone(),
            });
            let current = self.registry.read().await.clone();
            let mut next = current.instances.clone();
            next.insert(self.config.provider_instance_name.clone(), executable);
            *self.registry.write().await = Arc::new(ProviderRegistry { instances: next });
        }
        Ok(())
    }

    fn publish_refresh_event(
        &self,
        trigger: ProviderRefreshTrigger,
        outcome: ProviderRefreshOutcome,
    ) {
        let _ = self.refresh_events.send(ProviderRefreshEvent {
            provider_instance_name: self.config.provider_instance_name.clone(),
            trigger,
            outcome,
        });
    }

    async fn record_success(&self, at_ms: i64, state: ProviderHealthState) -> ProviderResult<()> {
        let _gate = self.commit_gate.read().await;
        if !self.is_current() {
            return Err(ProviderError::Stopped);
        }
        *self.health.write().await = ProviderHealth {
            state,
            consecutive_failures: 0,
            last_success_at_ms: Some(at_ms),
            last_attempt_at_ms: Some(at_ms),
            last_error: None,
        };
        Ok(())
    }

    async fn record_failure(&self, at_ms: i64, error: &ProviderError) {
        let _gate = self.commit_gate.read().await;
        if !self.is_current() {
            return;
        }
        let mut health = self.health.write().await;
        health.state = ProviderHealthState::Degraded;
        health.consecutive_failures = health.consecutive_failures.saturating_add(1);
        health.last_attempt_at_ms = Some(at_ms);
        health.last_error = Some(error.to_string());
    }

    fn is_current(&self) -> bool {
        !self.stopped.load(Ordering::Acquire)
            && self.current_generation.load(Ordering::Acquire) == self.generation
    }

    async fn run(self: Arc<Self>, mut stop_rx: watch::Receiver<bool>) {
        let failures = self.health.read().await.consecutive_failures;
        let mut delay = if failures == 0 {
            self.profile.refresh.interval
        } else {
            exponential_backoff(&self.profile.refresh, failures)
        };
        loop {
            tokio::select! {
                changed = stop_rx.changed() => {
                    if changed.is_err() || *stop_rx.borrow() {
                        break;
                    }
                }
                _ = tokio::time::sleep(delay) => {
                    match self.refresh_once(false, ProviderRefreshTrigger::Scheduled, true).await {
                        Ok(_) => delay = self.profile.refresh.interval,
                        Err(ProviderError::Stopped) => break,
                        Err(_) => {
                            let failures = self.health.read().await.consecutive_failures;
                            delay = exponential_backoff(&self.profile.refresh, failures);
                        }
                    }
                }
            }
        }
    }

    async fn stop(&self) {
        let _stop = self.stop_lock.lock().await;
        if self.stopped.load(Ordering::Acquire) {
            return;
        }
        {
            let _gate = self.commit_gate.write().await;
            self.stopped.store(true, Ordering::Release);
            self.current_generation.fetch_add(1, Ordering::AcqRel);
            let _ = self.stop_tx.send(true);
        }
        if let Some(task) = self.task.lock().await.take() {
            let _ = task.await;
        }
        let mut health = self.health.write().await;
        health.state = ProviderHealthState::Stopped;
        health.last_error = None;
    }
}

pub(crate) struct ProviderRuntimeManager {
    profiles: BTreeMap<String, Arc<ProviderProfile>>,
    credential_resolver: Arc<dyn CredentialResolver>,
    catalog: Arc<RwLock<Arc<CatalogSnapshot>>>,
    codecs: Arc<CodecRegistry>,
    store: Arc<dyn ProviderInventoryStore>,
    pub(super) runtimes: Mutex<BTreeMap<String, Arc<ProviderRuntime>>>,
    registry: Arc<RwLock<Arc<ProviderRegistry>>>,
    refresh_events: broadcast::Sender<ProviderRefreshEvent>,
    generations: Mutex<BTreeMap<String, Arc<AtomicU64>>>,
    lifecycle_lock: Mutex<()>,
}

impl ProviderRuntimeManager {
    pub(crate) fn new(
        profiles: impl IntoIterator<Item = ProviderProfile>,
        credential_resolver: Arc<dyn CredentialResolver>,
        catalog: Arc<CatalogSnapshot>,
        codecs: Arc<CodecRegistry>,
        store: Arc<dyn ProviderInventoryStore>,
    ) -> ProviderResult<Self> {
        let mut profile_map = BTreeMap::new();
        for profile in profiles {
            profile.validate()?;
            let id = profile.provider_profile_id.clone();
            if profile_map.insert(id.clone(), Arc::new(profile)).is_some() {
                return Err(ProviderError::InvalidConfiguration(format!(
                    "duplicate provider profile `{id}`"
                )));
            }
        }
        let (refresh_events, _) = broadcast::channel(64);
        Ok(Self {
            profiles: profile_map,
            credential_resolver,
            catalog: Arc::new(RwLock::new(catalog)),
            codecs,
            store,
            runtimes: Mutex::new(BTreeMap::new()),
            registry: Arc::new(RwLock::new(Arc::new(ProviderRegistry::default()))),
            refresh_events,
            generations: Mutex::new(BTreeMap::new()),
            lifecycle_lock: Mutex::new(()),
        })
    }

    pub(crate) async fn registry(&self) -> Arc<ProviderRegistry> {
        self.registry.read().await.clone()
    }

    pub(crate) fn subscribe_refresh_events(&self) -> broadcast::Receiver<ProviderRefreshEvent> {
        self.refresh_events.subscribe()
    }

    pub(crate) async fn current_catalog(&self) -> Arc<CatalogSnapshot> {
        self.catalog.read().await.clone()
    }

    pub(crate) async fn validate_draft(
        &self,
        draft: &ProviderDraftConfig,
        connection_contract: &ProviderConnectionContract,
        discovery: &dyn ProviderDiscovery,
        dynamic_login_resolver: Option<&dyn DynamicLoginCredentialResolver>,
    ) -> Result<ProviderDraftNegotiation, ProviderDraftValidationError> {
        let profile = self
            .profiles
            .get(&draft.provider_profile_id)
            .cloned()
            .ok_or_else(|| {
                ProviderDraftValidationError::from_provider_error(
                    ProviderDraftValidationStage::Protocol,
                    &ProviderError::UnknownProfile(draft.provider_profile_id.clone()),
                )
            })?;
        let connection = connection_contract
            .resolve(ProviderConnectionInput {
                base_url: draft.base_url.as_deref(),
                region: draft.region.as_deref(),
                workspace: draft.workspace.as_deref(),
                account: draft.account.as_deref(),
                operation_base_urls: Some(&draft.operation_base_urls),
            })
            .map_err(|error| {
                ProviderDraftValidationError::from_provider_error(
                    ProviderDraftValidationStage::Connection,
                    &error,
                )
            })?;
        draft.auth.validate().map_err(|error| {
            ProviderDraftValidationError::from_provider_error(
                ProviderDraftValidationStage::Authentication,
                &error,
            )
        })?;
        let profile = Arc::new(
            instance_profile(
                &profile,
                &draft.protocol_clients,
                draft.auth.credential_kind(),
                &self.codecs,
            )
            .map_err(|error| {
                let stage = if profile.accepts_any_adapter || !draft.protocol_clients.is_empty() {
                    ProviderDraftValidationStage::Protocol
                } else {
                    ProviderDraftValidationStage::Authentication
                };
                ProviderDraftValidationError::from_provider_error(stage, &error)
            })?,
        );
        let upstream = discovery
            .upstream_profile(&connection.base_url)
            .await
            .ready()
            .map_err(|error| {
                ProviderDraftValidationError::from_provider_error(
                    ProviderDraftValidationStage::Discovery,
                    &error,
                )
            })?
            .and_then(|answer| answer.base_url);
        let (credential_reference, credential) = match &draft.auth {
            ProviderAuthConfig::ApiKey {
                credential_ref,
                credential_kind,
            } => {
                let reference = CredentialReference {
                    reference: credential_ref.clone(),
                };
                require_credential(&profile, &reference).map_err(|error| {
                    ProviderDraftValidationError::from_provider_error(
                        ProviderDraftValidationStage::Authentication,
                        &error,
                    )
                })?;
                let descriptor = profile.credential_for(*credential_kind).map_err(|error| {
                    ProviderDraftValidationError::from_provider_error(
                        ProviderDraftValidationStage::Authentication,
                        &error,
                    )
                })?;
                let credential = self
                    .credential_resolver
                    .resolve(descriptor, &reference)
                    .await
                    .map_err(|error| {
                        ProviderDraftValidationError::from_provider_error(
                            ProviderDraftValidationStage::Authentication,
                            &error,
                        )
                    })?;
                (reference, credential)
            }
            ProviderAuthConfig::DynamicLogin { .. } => {
                let user_name = draft.dynamic_login_user_name.as_deref().unwrap_or_default();
                let mut context = draft
                    .auth
                    .dynamic_login_context(&draft.provider_instance_name, user_name)
                    .map_err(|error| {
                        ProviderDraftValidationError::from_provider_error(
                            ProviderDraftValidationStage::Authentication,
                            &error,
                        )
                    })?;
                if let Some(upstream) = &upstream {
                    context.login_endpoint = upstream.clone();
                }
                let resolver = dynamic_login_resolver.ok_or(ProviderDraftValidationError {
                    stage: ProviderDraftValidationStage::Authentication,
                    kind: ProviderRefreshFailure::UnknownDependency,
                    message: "dynamic login credential resolver is unavailable".into(),
                })?;
                let credential = resolver.resolve_dynamic(&context).await.map_err(|error| {
                    let stage = match error {
                        ProviderError::Discovery(_) => ProviderDraftValidationStage::Discovery,
                        ProviderError::IncompatibleProtocol(_) => {
                            ProviderDraftValidationStage::Protocol
                        }
                        _ => ProviderDraftValidationStage::Authentication,
                    };
                    ProviderDraftValidationError::from_provider_error(stage, &error)
                })?;
                (
                    CredentialReference {
                        reference: "dynamic-login".into(),
                    },
                    credential,
                )
            }
        };
        let instance = ProviderInstanceConfig {
            provider_instance_name: draft.provider_instance_name.clone(),
            provider_profile_id: draft.provider_profile_id.clone(),
            protocol_adapter_id: profile.default_protocol_adapter_id.clone(),
            protocol_clients: draft.protocol_clients.clone(),
            base_url: connection.base_url.clone(),
            operation_base_urls: connection.operation_base_urls.clone(),
            credential: credential_reference,
            credential_kind: draft.auth.credential_kind(),
            provider_rules_id: draft.provider_rules_id.clone(),
            region: connection.region.clone(),
            workspace: connection.workspace.clone(),
            account: connection.account.clone(),
            request_timeout: Duration::from_secs(120),
            auto_sync_models: false,
            instance_rules: draft.instance_rules.clone(),
        };
        instance.validate().map_err(|error| {
            ProviderDraftValidationError::from_provider_error(
                ProviderDraftValidationStage::Connection,
                &error,
            )
        })?;
        let context = DiscoveryContext {
            profile: &profile,
            instance: &instance,
            credential: &credential,
        };
        let discovered = match &upstream {
            Some(upstream) => discovery.discover_at(&context, upstream).await,
            None => discovery.discover(&context).await,
        };
        let discovered = discovered
            .map_err(|error| {
                let stage = match error {
                    ProviderError::Credential(_) => ProviderDraftValidationStage::Authentication,
                    ProviderError::IncompatibleProtocol(_) => ProviderDraftValidationStage::Protocol,
                    _ => ProviderDraftValidationStage::Discovery,
                };
                ProviderDraftValidationError::from_provider_error(stage, &error)
            })?;
        let catalog = self.catalog.read().await.clone();
        let inventory = InventoryBuilder::build_with_matcher(
            &profile,
            &instance,
            discovered,
            &catalog,
            &self.codecs,
            Some(discovery),
        )
        .map(|mut inventory| {
            inventory.upstream = upstream.map(|base_url| UpstreamBinding {
                asked: instance.base_url.clone(),
                base_url,
                recharge_url: None,
                manage_url: None,
            });
            inventory
        })
        .map_err(|error| {
            let stage = if matches!(
                error,
                ProviderError::Discovery(_) | ProviderError::DiscoveryResponse(_)
            ) {
                ProviderDraftValidationStage::Discovery
            } else {
                ProviderDraftValidationStage::Inventory
            };
            ProviderDraftValidationError::from_provider_error(stage, &error)
        })?;
        Ok(ProviderDraftNegotiation {
            protocol_adapter_id: instance.protocol_adapter_id,
            inventory: Arc::new(inventory),
        })
    }

    pub(crate) async fn start(
        &self,
        config: ProviderInstanceConfig,
        discovery: Arc<dyn ProviderDiscovery>,
    ) -> ProviderResult<Arc<ExecutableProviderInstance>> {
        let _lifecycle = self.lifecycle_lock.lock().await;
        if self
            .runtimes
            .lock()
            .await
            .contains_key(&config.provider_instance_name)
        {
            return Err(ProviderError::DuplicateInstance(
                config.provider_instance_name,
            ));
        }
        self.start_unpublished(config, discovery).await
    }

    async fn start_unpublished(
        &self,
        mut config: ProviderInstanceConfig,
        discovery: Arc<dyn ProviderDiscovery>,
    ) -> ProviderResult<Arc<ExecutableProviderInstance>> {
        config.validate()?;
        let profile = self
            .profiles
            .get(&config.provider_profile_id)
            .cloned()
            .ok_or_else(|| ProviderError::UnknownProfile(config.provider_profile_id.clone()))?;
        let profile = Arc::new(instance_profile(
            &profile,
            &config.protocol_clients,
            config.credential_kind,
            &self.codecs,
        )?);
        require_credential(&profile, &config.credential)?;
        config.protocol_adapter_id = profile.default_protocol_adapter_id.clone();
        let config = Arc::new(config);
        let generation_cell = {
            let mut generations = self.generations.lock().await;
            generations
                .entry(config.provider_instance_name.clone())
                .or_insert_with(|| Arc::new(AtomicU64::new(0)))
                .clone()
        };
        let generation = generation_cell.fetch_add(1, Ordering::AcqRel) + 1;
        let (stop_tx, stop_rx) = watch::channel(false);
        let catalog = self.catalog.read().await.clone();
        let placeholder = empty_inventory(&profile, &config, catalog.target_revision_seq());
        let runtime = Arc::new(ProviderRuntime {
            config: config.clone(),
            profile: profile.clone(),
            discovery,
            credential_resolver: self.credential_resolver.clone(),
            catalog: self.catalog.clone(),
            codecs: self.codecs.clone(),
            store: self.store.clone(),
            registry: self.registry.clone(),
            refresh_events: self.refresh_events.clone(),
            generation,
            current_generation: generation_cell,
            current_candidate_seq: AtomicU64::new(0),
            commit_gate: RwLock::new(()),
            refresh_lock: Mutex::new(()),
            inventory: RwLock::new(Arc::new(placeholder)),
            last_discovery: RwLock::new(None),
            upstream_status: std::sync::RwLock::new(None),
            upstream_recheck: Mutex::new(None),
            health: RwLock::new(ProviderHealth::default()),
            stopped: AtomicBool::new(false),
            stop_tx,
            task: Mutex::new(None),
            stop_lock: Mutex::new(()),
        });

        let inventory = match runtime
            .refresh_once(true, ProviderRefreshTrigger::Initial, false)
            .await
        {
            Ok(inventory) => inventory,
            Err(discovery_error) => match load_lkgs(&runtime).await {
                Ok(Some(inventory)) => inventory,
                Ok(None) => match profile.default_inventory.clone() {
                    Some(default) => Arc::new(InventoryBuilder::build_with_matcher(
                        &profile,
                        &config,
                        default,
                        &catalog,
                        &self.codecs,
                        Some(runtime.discovery.as_ref()),
                    )?),
                    // A Provider that is not answering yet (it may start after
                    // AICC) is kept with no models and retried by its refresh
                    // loop, like one that fell back to its last inventory.
                    None if config.auto_sync_models && retried_on_schedule(&discovery_error) => {
                        log::warn!(
                            "provider {} has no inventory yet; retrying discovery: {}",
                            config.provider_instance_name,
                            discovery_error
                        );
                        let mut placeholder =
                            empty_inventory(&profile, &config, catalog.target_revision_seq());
                        placeholder.health = ProviderHealthState::Unavailable;
                        Arc::new(placeholder)
                    }
                    None => return Err(discovery_error),
                },
                Err(_) => return Err(discovery_error),
            },
        };
        *runtime.inventory.write().await = inventory.clone();
        let executable = Arc::new(ExecutableProviderInstance {
            config: config.clone(),
            profile,
            inventory,
            generation,
            runtime: runtime.clone(),
        });
        {
            let mut runtimes = self.runtimes.lock().await;
            if runtimes
                .insert(config.provider_instance_name.clone(), runtime.clone())
                .is_some()
            {
                runtime.stop().await;
                return Err(ProviderError::DuplicateInstance(
                    config.provider_instance_name.clone(),
                ));
            }
        }
        self.publish_instance(executable.clone()).await;
        if config.auto_sync_models {
            *runtime.task.lock().await = Some(tokio::spawn(runtime.clone().run(stop_rx)));
        }
        Ok(executable)
    }

    pub(crate) async fn refresh(
        &self,
        provider_instance_name: &str,
    ) -> ProviderResult<Arc<ProviderInventorySnapshot>> {
        let runtime = self
            .runtimes
            .lock()
            .await
            .get(provider_instance_name)
            .cloned()
            .ok_or_else(|| ProviderError::UnknownInstance(provider_instance_name.into()))?;
        runtime
            .refresh_once(true, ProviderRefreshTrigger::Manual, true)
            .await
    }

    #[cfg(test)]
    pub(crate) async fn build_inventory_candidate(
        &self,
        provider_instance_name: &str,
    ) -> ProviderResult<ProviderInventoryCandidate> {
        let runtime = self.runtime(provider_instance_name).await?;
        let _refresh = runtime.refresh_lock.lock().await;
        runtime.build_candidate(false).await
    }

    #[cfg(test)]
    pub(crate) async fn commit_inventory_candidate(
        &self,
        candidate: ProviderInventoryCandidate,
        trigger: ProviderRefreshTrigger,
    ) -> ProviderResult<Arc<ProviderInventorySnapshot>> {
        let runtime = self.runtime(&candidate.provider_instance_name).await?;
        let attempt_at_ms = now_ms()?;
        match runtime.commit_candidate(&candidate, true).await {
            Ok(()) => {
                runtime
                    .record_success(attempt_at_ms, candidate.inventory.health)
                    .await?;
                runtime.publish_refresh_event(
                    trigger,
                    ProviderRefreshOutcome::Committed {
                        changed: true,
                        inventory_revision: candidate.inventory.inventory_revision.clone(),
                        metadata_applied_seq: candidate.inventory.metadata_applied_seq,
                    },
                );
                Ok(candidate.inventory)
            }
            Err(error) => {
                if !matches!(error, ProviderError::StaleCandidate) {
                    runtime.record_failure(attempt_at_ms, &error).await;
                }
                runtime.publish_refresh_event(
                    trigger,
                    ProviderRefreshOutcome::Failed {
                        kind: ProviderRefreshFailure::from_error(&error),
                    },
                );
                Err(error)
            }
        }
    }

    /// Rebuilds inventories for `catalog`: every instance, or only `only`.
    pub(crate) async fn reconcile_inventory(
        &self,
        catalog: Arc<CatalogSnapshot>,
        only: Option<&BTreeSet<String>>,
    ) -> Vec<ProviderRefreshEvent> {
        let previous = std::mem::replace(&mut *self.catalog.write().await, catalog.clone());
        let inventory_inputs_unchanged = previous.inventory_fingerprint().is_some()
            && previous.inventory_fingerprint() == catalog.inventory_fingerprint();
        let runtimes: Vec<_> = self
            .runtimes
            .lock()
            .await
            .iter()
            .filter(|(name, _)| only.is_none_or(|only| only.contains(*name)))
            .map(|(_, runtime)| runtime.clone())
            .collect();
        let mut results = Vec::with_capacity(runtimes.len());
        for runtime in runtimes {
            let up_to_date = runtime.inventory.read().await.metadata_applied_seq
                == previous.target_revision_seq();
            let refreshed = if inventory_inputs_unchanged && up_to_date {
                runtime.restamp().await
            } else {
                match runtime
                    .discovery
                    .refresh_catalog(&catalog, &runtime.profile.provider_profile_id)
                    .await
                {
                    Ok(()) => {
                        runtime
                            .refresh_once(true, ProviderRefreshTrigger::Reconciliation, true)
                            .await
                    }
                    Err(error) => Err(error),
                }
            };
            let outcome = match refreshed {
                Ok(inventory) => ProviderRefreshOutcome::Committed {
                    changed: true,
                    inventory_revision: inventory.inventory_revision.clone(),
                    metadata_applied_seq: inventory.metadata_applied_seq,
                },
                Err(error) => ProviderRefreshOutcome::Failed {
                    kind: ProviderRefreshFailure::from_error(&error),
                },
            };
            results.push(ProviderRefreshEvent {
                provider_instance_name: runtime.config.provider_instance_name.clone(),
                trigger: ProviderRefreshTrigger::Reconciliation,
                outcome,
            });
        }
        results
    }

    pub(crate) async fn shutdown(&self) {
        let _lifecycle = self.lifecycle_lock.lock().await;
        let runtimes = {
            let mut runtimes = self.runtimes.lock().await;
            std::mem::take(&mut *runtimes)
        };
        for runtime in runtimes.values() {
            runtime.stop().await;
        }
        *self.registry.write().await = Arc::new(ProviderRegistry::default());
    }

    async fn publish_instance(&self, instance: Arc<ExecutableProviderInstance>) {
        let current = self.registry.read().await.clone();
        let mut next = current.instances.clone();
        next.insert(instance.config.provider_instance_name.clone(), instance);
        *self.registry.write().await = Arc::new(ProviderRegistry { instances: next });
    }

    #[cfg(test)]
    pub(super) async fn runtime(&self, name: &str) -> ProviderResult<Arc<ProviderRuntime>> {
        self.runtimes
            .lock()
            .await
            .get(name)
            .cloned()
            .ok_or_else(|| ProviderError::UnknownInstance(name.into()))
    }
}

async fn load_lkgs(
    runtime: &ProviderRuntime,
) -> ProviderResult<Option<Arc<ProviderInventorySnapshot>>> {
    let Some(record) = runtime
        .store
        .load(&runtime.config.provider_instance_name)
        .await?
    else {
        return Ok(None);
    };
    if record.provider_profile_id != runtime.profile.provider_profile_id
        || record.protocol_adapter_id != runtime.config.protocol_adapter_id
    {
        return Ok(None);
    }
    let inventory: ProviderInventorySnapshot = serde_json::from_value(record.snapshot.clone())
        .map_err(|error| ProviderError::Inventory(error.to_string()))?;
    validate_inventory_identity(&inventory, &runtime.profile, &runtime.config)?;
    if inventory.instance_rules_fingerprint != instance_rules_fingerprint(&runtime.config) {
        return Ok(None);
    }
    if inventory.provider_model_list_fingerprint != record.provider_model_list_fingerprint
        || inventory.metadata_applied_seq != record.metadata_applied_seq
        || inventory.inventory_revision != record.inventory_revision
        || inventory.discovered_at_ms != record.discovered_at_ms
    {
        return Err(ProviderError::Inventory(
            "LKGS row columns do not match its inventory snapshot".into(),
        ));
    }
    let mut model_ids = BTreeSet::new();
    for model in &inventory.models {
        if !model_ids.insert(&model.provider_model_id) {
            return Err(ProviderError::Inventory(
                "LKGS contains duplicate provider model IDs".into(),
            ));
        }
        for api_type in &model.api_types {
            let name = api_type_name(*api_type)?;
            let operation = model.operations.get(&name).ok_or_else(|| {
                ProviderError::Inventory("LKGS model is missing an operation binding".into())
            })?;
            let binding = crate::protocol::BindingRef::parse(operation, &model.protocol_adapter_id);
            if !runtime
                .profile
                .protocol_clients()
                .contains(&binding.protocol_adapter_id)
            {
                return Err(ProviderError::Inventory(
                    "LKGS model binds a protocol adapter the instance no longer uses".into(),
                ));
            }
            runtime
                .codecs
                .operation_descriptor(&binding.protocol_adapter_id, &binding.operation_id, *api_type)
                .map_err(|error| ProviderError::Inventory(error.to_string()))?;
        }
    }
    Ok(Some(Arc::new(inventory)))
}

fn validate_inventory_identity(
    inventory: &ProviderInventorySnapshot,
    profile: &ProviderProfile,
    instance: &ProviderInstanceConfig,
) -> ProviderResult<()> {
    if inventory.schema_version != INVENTORY_SCHEMA_VERSION
        || inventory.provider_instance_name != instance.provider_instance_name
        || inventory.provider_profile_id != profile.provider_profile_id
        || inventory.protocol_adapter_id != instance.protocol_adapter_id
        || inventory.provider_model_list_fingerprint.trim().is_empty()
    {
        return Err(ProviderError::Inventory(
            "LKGS identity or schema does not match the provider instance".into(),
        ));
    }
    Ok(())
}

/// Failures of the Provider's answer, which a later attempt may not repeat;
/// a configuration error fails the same way every time.
fn retried_on_schedule(error: &ProviderError) -> bool {
    matches!(
        ProviderRefreshFailure::from_error(error),
        ProviderRefreshFailure::Discovery | ProviderRefreshFailure::Credential
    )
}

fn empty_inventory(
    profile: &ProviderProfile,
    instance: &ProviderInstanceConfig,
    metadata_applied_seq: u64,
) -> ProviderInventorySnapshot {
    ProviderInventorySnapshot {
        instance_rules_fingerprint: instance_rules_fingerprint(instance),
        discovered_model_ids: Default::default(),
        schema_version: INVENTORY_SCHEMA_VERSION,
        provider_instance_name: instance.provider_instance_name.clone(),
        provider_profile_id: profile.provider_profile_id.clone(),
        protocol_adapter_id: instance.protocol_adapter_id.clone(),
        provider_model_list_fingerprint: "pending".into(),
        metadata_applied_seq,
        inventory_revision: None,
        discovered_at_ms: 0,
        health: ProviderHealthState::Unknown,
        models: Vec::new(),
        filtered_capabilities: Vec::new(),
        unmatched_models: Vec::new(),
        unavailable_presets: Vec::new(),
        upstream: None,
    }
}

/// An instance without a credential runs only where its Provider says one is
/// not required.
fn require_credential(
    profile: &ProviderProfile,
    reference: &CredentialReference,
) -> ProviderResult<()> {
    if reference.is_anonymous() && profile.credential_required {
        return Err(ProviderError::Credential(format!(
            "provider profile `{}` requires a credential",
            profile.provider_profile_id
        )));
    }
    Ok(())
}

/// The profile one instance runs with: a custom instance's own clients, or a
/// Known Provider's with the credential kind the instance chose.
fn instance_profile(
    profile: &ProviderProfile,
    protocol_clients: &[ProtocolClientProfile],
    credential_kind: Option<CredentialKind>,
    codecs: &CodecRegistry,
) -> ProviderResult<ProviderProfile> {
    if profile.accepts_any_adapter {
        crate::provider::builtin::custom_profile_for_clients(
            profile,
            protocol_clients,
            credential_kind,
            codecs,
        )
    } else if !protocol_clients.is_empty() {
        Err(ProviderError::InvalidConfiguration(format!(
            "provider profile `{}` takes its protocol clients from its catalog",
            profile.provider_profile_id
        )))
    } else {
        profile.with_credential(credential_kind)
    }
}
