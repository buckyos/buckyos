use super::*;

pub(crate) struct SystemConfigSettingsStore {
    service_url: String,
}

impl SystemConfigSettingsStore {
    pub(crate) fn new(service_url: impl Into<String>) -> Self {
        Self {
            service_url: service_url.into(),
        }
    }

    fn client(&self, token: &str) -> SystemConfigClient {
        SystemConfigClient::new(Some(&self.service_url), Some(token))
    }
}

#[async_trait]
impl SettingsStore for SystemConfigSettingsStore {
    async fn load(&self, token: &str) -> Result<StoredSettings, RPCErrors> {
        let value = self
            .client(token)
            .get(crate::settings::AICC_SETTINGS_KEY)
            .await
            .map_err(to_rpc_error)?;
        Ok(StoredSettings {
            document: SettingsDocument::parse(value.version, &value.value).map_err(to_rpc_error)?,
        })
    }

    async fn compare_and_swap(
        &self,
        token: &str,
        expected_revision: u64,
        settings: &AiccSettings,
    ) -> Result<u64, RPCErrors> {
        let client = self.client(token);
        let serialized = serde_json::to_string(&buckyos_api::StoredAiccSettings::V1(settings))
            .map_err(to_rpc_error)?;
        let mut actions = HashMap::new();
        actions.insert(
            crate::settings::AICC_SETTINGS_KEY.to_string(),
            KVAction::Update(serialized.clone()),
        );
        client
            .exec_tx(
                actions,
                Some((
                    crate::settings::AICC_SETTINGS_KEY.to_string(),
                    expected_revision,
                )),
            )
            .await
            .map_err(|error| {
                conflict_error(expected_revision, expected_revision.saturating_add(1))
                    .or_reason(error)
            })?;
        let persisted = client
            .get(crate::settings::AICC_SETTINGS_KEY)
            .await
            .map_err(to_rpc_error)?;
        if persisted.value != serialized {
            return Err(RPCErrors::ReasonError(
                "settings changed after compare-and-swap".to_string(),
            ));
        }
        Ok(persisted.version)
    }
}

trait RpcErrorContext {
    fn or_reason(self, source: impl std::fmt::Display) -> RPCErrors;
}

impl RpcErrorContext for RPCErrors {
    fn or_reason(self, source: impl std::fmt::Display) -> RPCErrors {
        RPCErrors::ReasonError(format!("{self}: {source}"))
    }
}

pub(crate) struct StorageQueryPort {
    storage: Arc<AiccStorage>,
}

impl StorageQueryPort {
    pub(crate) fn new(storage: Arc<AiccStorage>) -> Self {
        Self { storage }
    }
}

#[async_trait]
impl UsageQueryPort for StorageQueryPort {
    async fn query_usage(
        &self,
        request: QueryUsageRequest,
    ) -> Result<QueryUsageResponse, RPCErrors> {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(to_rpc_error)?
            .as_millis() as i64;
        self.storage
            .query_usage(&request, now_ms)
            .await
            .map_err(to_rpc_error)
    }

    async fn query_trace(
        &self,
        tenant_id: &str,
        request: QueryRouteTraceRequest,
    ) -> Result<QueryRouteTraceResponse, RPCErrors> {
        self.storage
            .query_route_traces(tenant_id, &request)
            .await
            .map_err(to_rpc_error)
    }
}

pub(crate) struct FeedMetadataPort {
    feed: Arc<config_feed::ConfigFeed>,
    runtime: Arc<RuntimeState>,
}

impl FeedMetadataPort {
    pub(crate) fn new(feed: Arc<config_feed::ConfigFeed>, runtime: Arc<RuntimeState>) -> Self {
        Self { feed, runtime }
    }

    async fn view(&self) -> Result<MetadataFeedStatus, RPCErrors> {
        let feed = serde_json::to_value(self.feed.status().await).map_err(to_rpc_error)?;
        let runtime = self.runtime.metadata_status().await;
        Ok(MetadataFeedStatus {
            generation: self.feed.current().generation,
            feed,
            providers: runtime
                .providers
                .into_iter()
                .map(|(name, state)| MetadataProviderStatus {
                    provider_instance_name: name,
                    metadata_applied_seq: state.metadata_applied_seq,
                    routable: state.routable,
                    last_error: state.last_error,
                })
                .collect(),
        })
    }
}

#[async_trait]
impl DriverMetadataPort for FeedMetadataPort {
    async fn status(&self) -> Result<MetadataFeedStatus, RPCErrors> {
        self.view().await
    }

    async fn check_now(&self) -> Result<MetadataFeedCheckNowResponse, RPCErrors> {
        let report = self.feed.check_now().await.map_err(to_rpc_error)?;
        Ok(MetadataFeedCheckNowResponse {
            report: serde_json::to_value(report).map_err(to_rpc_error)?,
            status: self.view().await?,
        })
    }

    async fn items(&self) -> Result<MetadataItemsListResponse, RPCErrors> {
        let merged = self.feed.current();
        Ok(MetadataItemsListResponse {
            generation: merged.generation,
            items: merged
                .summaries()
                .into_iter()
                .map(serde_json::to_value)
                .collect::<Result<_, _>>()
                .map_err(to_rpc_error)?,
        })
    }
}

pub(crate) struct RuntimeServiceAdapter {
    runtime: Arc<RuntimeState>,
    codecs: Arc<CodecRegistry>,
    storage: Arc<AiccStorage>,
}

impl RuntimeServiceAdapter {
    pub(crate) fn new(runtime: Arc<RuntimeState>, codecs: Arc<CodecRegistry>, storage: Arc<AiccStorage>) -> Self {
        Self { runtime, codecs, storage }
    }

    async fn snapshot(&self) -> RuntimeAdminSnapshot {
        let mut snapshot = runtime_admin_snapshot(self.runtime.capture().await.as_ref(), self.codecs.as_ref());
        for provider in snapshot.providers.iter_mut().filter(|provider| {
            provider.provider_profile_id == "custom" && provider.discovered_model_ids.is_empty()
                && provider.inventory.state != ProviderInstanceInventoryState::Loaded
        }) {
            if let Ok(Some(record)) = self.storage.load_inventory(&provider.provider_instance_name).await {
                if record.provider_profile_id == provider.provider_profile_id
                    && record.protocol_adapter_id == provider.protocol_adapter_id
                {
                    provider.discovered_model_ids = record.snapshot.get("discovered_model_ids")
                        .and_then(|value| serde_json::from_value(value.clone()).ok()).unwrap_or_default();
                }
            }
        }
        snapshot
    }
}

struct PreparedRuntimeAdapter {
    prepared: PreparedRuntimeMutation,
    codecs: Arc<CodecRegistry>,
}

#[async_trait]
impl PreparedSettingsRuntime for PreparedRuntimeAdapter {
    fn expected_revision(&self) -> u64 {
        self.prepared.expected_settings_revision()
    }

    fn settings_revision(&self) -> u64 {
        self.prepared.settings_revision()
    }

    async fn publish(self: Box<Self>) -> Result<RuntimeAdminSnapshot, RPCErrors> {
        let Self { prepared, codecs } = *self;
        let snapshot = prepared.publish().await;
        Ok(runtime_admin_snapshot(snapshot.as_ref(), codecs.as_ref()))
    }

    async fn discard(self: Box<Self>) {
        self.prepared.discard().await;
    }
}

#[async_trait]
impl ServiceRuntime for RuntimeServiceAdapter {
    async fn capture(&self) -> Result<RuntimeAdminSnapshot, RPCErrors> {
        Ok(self.snapshot().await)
    }

    async fn settings_revision(&self) -> Result<u64, RPCErrors> {
        Ok(self.runtime.capture().await.settings_revision)
    }

    async fn preview_provider_rules(&self, request: ProviderRulesPreviewRequest) -> Result<ProviderRulesPreviewResponse, RPCErrors> {
        let snapshot = self.runtime.capture().await;
        let settings = snapshot.settings.providers.iter()
            .find(|provider| provider.provider_instance_name == request.provider_instance_name)
            .ok_or_else(|| RPCErrors::ReasonError("unknown provider instance".into()))?;
        if settings.provider_profile_id != "custom" {
            return Err(RPCErrors::ReasonError("rule previews require a custom provider".into()));
        }
        let catalog = snapshot.catalog.with_instance_catalog(&request.provider_instance_name, &request.rules_catalog)
            .map_err(|error| RPCErrors::ReasonError(error.to_string()))?;
        let mut settings = settings.clone();
        settings.instance_rules.get_or_insert_with(Default::default).model_driver_overrides.clear();
        let id = CatalogSnapshot::instance_rules_id(&request.provider_instance_name);
        Ok(ProviderRulesPreviewResponse {
            resolved_model_rules: resolved_provider_model_rules(&catalog, &settings, Some(&id), None, &request.model_ids),
        })
    }

    async fn prepare_settings(
        &self,
        settings: SettingsDocument,
    ) -> Result<Box<dyn PreparedSettingsRuntime>, RPCErrors> {
        let prepared = self
            .runtime
            .prepare_reload(settings)
            .await
            .map_err(to_rpc_error)?;
        Ok(Box::new(PreparedRuntimeAdapter {
            prepared,
            codecs: self.codecs.clone(),
        }))
    }

    async fn refresh_provider(
        &self,
        provider_instance_name: &str,
    ) -> Result<RuntimeAdminSnapshot, RPCErrors> {
        let snapshot = self
            .runtime
            .refresh_provider(provider_instance_name)
            .await
            .map_err(to_rpc_error)?;
        Ok(runtime_admin_snapshot(
            snapshot.as_ref(),
            self.codecs.as_ref(),
        ))
    }
}

pub(crate) struct TaskManagerExecutionPort;

impl TaskManagerExecutionPort {
    pub(crate) fn new() -> Self {
        Self
    }

    async fn client(&self, operation: &str) -> Result<TaskManagerClient, buckyos_api::AiccError> {
        get_buckyos_api_runtime()
            .map_err(|err| task_manager_error(format!("{operation}.runtime"), err))?
            .get_task_mgr_client()
            .await
            .map_err(|err| task_manager_error(format!("{operation}.get_task_mgr_client"), err))
    }
}

/// TaskMgr task input of an `aicc.compute/v1` task
/// (`buckyos_api::AiccComputeTaskRequest` under `input.request`).
pub(crate) fn task_input_json(
    tenant_id: &str,
    trace_id: Option<&str>,
    view: TaskRequestView,
) -> Value {
    let mut request = json!({
        "version": 1,
        "tenant_id": tenant_id,
        "trace_id": trace_id,
    });
    match view {
        TaskRequestView::Inline(body) => request["request"] = body,
        TaskRequestView::Summary(summary) => request["request_summary"] = summary,
        TaskRequestView::Sensitive { bytes, fingerprint } => {
            request["request_summary"] = json!({
                "reason": "sensitive",
                "bytes": bytes,
                "fingerprint": fingerprint,
            });
        }
    }
    json!({ "request": request })
}

#[async_trait]
impl TaskManagerPort for TaskManagerExecutionPort {
    async fn ensure_task(&self, spec: TaskSpec) -> Result<TaskBinding, buckyos_api::AiccError> {
        let operation = format!(
            "create_delegated_task method={} trace_id={} idempotency_key={}",
            spec.method,
            spec.trace_id.as_deref().unwrap_or("<none>"),
            spec.idempotency_key
        );
        let task = self
            .client(&operation)
            .await?
            .create_delegated_task(CreateDelegatedTaskReq {
                task_id: None,
                name: format!("AICC {}", spec.method),
                schema_id: AICC_COMPUTE_TASK_SCHEMA_ID.to_string(),
                schema_version: None,
                input: task_input_json(&spec.tenant_id, spec.trace_id.as_deref(), spec.input),
                creator: spec.creator,
                runner_app_instance_id: None,
                parent_id: spec.parent_id,
                child_control_policy: None,
                policy_preset: None,
                permission_boundary: false,
                storage_domain: None,
                idempotency_key: spec.idempotency_key,
                retry_of: None,
                supersedes: None,
                message: None,
            })
            .await
            .map_err(|err| task_manager_error(operation, err))?;
        Ok(TaskBinding {
            event_ref: buckyos_api::task_mgr_task_event_path(&task.task_id),
            task_id: task.task_id,
        })
    }

    async fn report_state(
        &self,
        task_id: &str,
        state: ExecutionState,
        data: Value,
    ) -> Result<(), buckyos_api::AiccError> {
        if matches!(state, ExecutionState::Running) {
            let operation = format!("runner_start task_id={task_id}");
            self.client(&operation)
                .await?
                .runner_start(task_id)
                .await
                .map_err(|err| task_manager_error(operation, err))?;
        }
        let operation = format!("runner_progress task_id={task_id} state={state:?}");
        self.client(&operation)
            .await?
            .runner_progress(task_id, Some(data), None)
            .await
            .map(|_| ())
            .map_err(|err| task_manager_error(operation, err))
    }

    async fn commit_result(
        &self,
        task_id: &str,
        output: &ExecutionOutput,
    ) -> Result<(), buckyos_api::AiccError> {
        let operation = format!("runner_complete task_id={task_id}");
        self.client(&operation)
            .await?
            .runner_complete(task_id, task_result_payload(output)?)
            .await
            .map(|_| ())
            .map_err(|err| task_manager_error(operation, err))
    }

    async fn fail_task(
        &self,
        task_id: &str,
        error: &buckyos_api::AiccError,
    ) -> Result<(), buckyos_api::AiccError> {
        let operation = format!(
            "runner_fail task_id={} error_code={}",
            task_id,
            error.code.as_str()
        );
        self.client(&operation)
            .await?
            .runner_fail(
                task_id,
                error.code.as_str(),
                error.message.clone(),
                Some(error.to_task_event_data()),
            )
            .await
            .map(|_| ())
            .map_err(|err| task_manager_error(operation, err))
    }

    async fn cancel_task(
        &self,
        task_id: &str,
        controller: ActorRef,
    ) -> Result<(), buckyos_api::AiccError> {
        let operation = format!(
            "request_delegated_control action=cancel task_id={task_id} user_id={} caller_app_id={}",
            controller.user_id, controller.app_id
        );
        let client = self.client(&operation).await?;
        let request_id = format!("aicc-cancel-{}", next_inference_id());
        let requested = client
            .request_delegated_control(RequestDelegatedControlReq {
                controller,
                task_id: task_id.to_string(),
                action: TaskControlAction::Cancel,
                request_id: request_id.clone(),
                expected_revision: None,
            })
            .await
            .map_err(|err| task_manager_error(operation.clone(), err))?;
        let task = match requested {
            RequestControlResult::Task { task } => task,
            RequestControlResult::Batch { .. } => {
                return Err(task_manager_error(
                    operation,
                    RPCErrors::ReasonError(
                        "TaskMgr returned a batch result for a single task cancellation"
                            .to_string(),
                    ),
                ));
            }
        };
        let app_instance_id = match &task.executor {
            TaskExecutor::App {
                app_instance_id, ..
            } => app_instance_id.clone(),
            _ => None,
        };
        let ack_operation = format!(
            "ack_control action=cancel task_id={} request_id={request_id}",
            task.task_id
        );
        let mut ack = AckControlReq {
            envelope: RunnerWriteEnvelope {
                task_id: task.task_id,
                app_instance_id,
                runner_epoch: task.runner_epoch,
                expected_revision: task.revision,
            },
            request_id,
            applied: true,
            reject_reason: None,
        };
        match client.ack_control(ack.clone()).await {
            Err(err)
                if buckyos_api::task_mgr_error_code(&err)
                    == Some(buckyos_api::TASK_ERR_REVISION_CONFLICT) =>
            {
                let fresh = client
                    .get_task(task_id)
                    .await
                    .map_err(|err| task_manager_error(&ack_operation, err))?;
                ack.envelope.expected_revision = fresh.revision;
                client.ack_control(ack).await
            }
            result => result,
        }
        .map(|_| ())
        .map_err(|err| task_manager_error(ack_operation, err))
    }
}
