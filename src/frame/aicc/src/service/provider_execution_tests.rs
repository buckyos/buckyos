use super::*;

#[test]
fn native_result_usage_keeps_result_values_and_fills_status_settlement() {
    let mut output = ProtocolOutput {
        value: Value::Null,
        usage: Some(buckyos_api::AiUsage {
            request_units: Some(1),
            ..Default::default()
        }),
        artifacts: Vec::new(),
    };
    merge_native_result_usage(
        &mut output,
        Some(buckyos_api::AiUsage {
            reported_cost: Some(0.5),
            cost: Some(buckyos_api::AiCost::new(0.5, "USD")),
            video_seconds: Some(8.0),
            ..Default::default()
        }),
        Some(10.0),
    );
    let usage = output.usage.as_ref().unwrap();
    assert_eq!(usage.request_units, Some(1));
    assert_eq!(usage.reported_cost, Some(0.5));
    assert_eq!(usage.cost, Some(buckyos_api::AiCost::new(0.5, "USD")));
    assert_eq!(usage.video_seconds, Some(8.0));

    let mut existing = ProtocolOutput {
        value: Value::Null,
        usage: Some(buckyos_api::AiUsage {
            reported_cost: Some(0.25),
            cost: Some(buckyos_api::AiCost::new(0.25, "CNY")),
            video_seconds: Some(4.0),
            ..Default::default()
        }),
        artifacts: Vec::new(),
    };
    merge_native_result_usage(
        &mut existing,
        Some(buckyos_api::AiUsage {
            reported_cost: Some(0.5),
            cost: Some(buckyos_api::AiCost::new(0.5, "USD")),
            video_seconds: Some(8.0),
            ..Default::default()
        }),
        None,
    );
    let usage = existing.usage.unwrap();
    assert_eq!(usage.reported_cost, Some(0.25));
    assert_eq!(usage.cost, Some(buckyos_api::AiCost::new(0.25, "CNY")));
    assert_eq!(usage.video_seconds, Some(4.0));

    let mut empty = ProtocolOutput {
        value: Value::Null,
        usage: None,
        artifacts: Vec::new(),
    };
    merge_native_result_usage(&mut empty, None, None);
    assert!(empty.usage.is_none());
}

#[test]
fn artifact_materialization_does_not_recollect_replaced_value_resource() {
    let inline = buckyos_api::ResourceRef::Base64 {
        mime: "audio/mpeg".to_owned(),
        data_base64: "dGVzdA==".to_owned(),
    };
    let named = buckyos_api::ResourceRef::NamedObject {
        obj_id: ndn_lib::ObjId::new("cyfile:010203").unwrap(),
    };
    let mut value = serde_json::to_value(&inline).unwrap();

    replace_resource_ref_value(&mut value, &inline, &named).unwrap();

    let mut remaining = Vec::new();
    collect_inline_base64_resource_refs(&value, &mut remaining);
    assert!(remaining.is_empty());
}

#[test]
fn decision_result_is_checked_before_success_including_alias_version_drift() {
    let request = buckyos_api::DecisionEvaluateRequest::new(
        "jev-latest@test",
        serde_json::json!({"kind":"url","url":"opaque state"}),
        vec![buckyos_api::DecisionQuestion::Boolean {
            id: "q".into(),
            instructions: serde_json::json!("Test"),
            criteria: None,
        }],
    );
    let output = |value| ProtocolOutput {
        value,
        usage: None,
        artifacts: Vec::new(),
    };
    let valid = serde_json::json!({"model":"jev-1.13.0","answers":[{"id":"q","type":"boolean","probability_true":0.8}]});
    assert!(RuntimeProviderExecutionPort::validate_decision_output(
        &request,
        "jev-1.13.0",
        output(valid.clone())
    )
    .is_ok());
    assert!(RuntimeProviderExecutionPort::validate_decision_output(
        &request,
        "jev-2.0.0",
        output(valid)
    )
    .is_err());
    for answers in [
        serde_json::json!([]),
        serde_json::json!([{"id":"q","type":"boolean","probability_true":1.1}]),
        serde_json::json!([{"id":"other","type":"boolean","probability_true":0.8}]),
    ] {
        assert!(RuntimeProviderExecutionPort::validate_decision_output(
            &request,
            "jev-1.13.0",
            output(serde_json::json!({"answers":answers}))
        )
        .is_err());
    }
}

#[test]
fn health_failure_kind_scopes_account_exhaustion_and_model_capability_errors() {
    let exhausted = ProtocolError::new(
        ProtocolErrorKind::Transport,
        "OpenAI 1113: 余额不足或无可用资源包,请充值。",
    );
    assert_eq!(
        health_failure_kind(&exhausted),
        HealthFailureKind::BalanceExhausted
    );
    // A quota of a window is the account's, but no balance to top up.
    let quota = ProtocolError::new(ProtocolErrorKind::ProviderRejected, "quota exhausted");
    assert_eq!(health_failure_kind(&quota), HealthFailureKind::Permanent);

    let thinking_unsupported = ProtocolError::new(
        ProtocolErrorKind::Transport,
        "OpenAI 1210: 该模型始终思考，不支持关闭思考；请使用 low、high 或 max。",
    );
    assert_eq!(
        health_failure_kind(&thinking_unsupported),
        HealthFailureKind::ModelUnavailable
    );

    let timeout = ProtocolError::new(ProtocolErrorKind::Timeout, "timed out");
    assert_eq!(health_failure_kind(&timeout), HealthFailureKind::Transient);
}

#[test]
fn artifact_reference_retry_detection_is_narrow() {
    let expired = ProtocolError::invalid_request("video id expired");
    assert!(RuntimeProviderExecutionPort::should_retry_without_provider_artifact_id(&expired));

    let missing = ProtocolError::invalid_request("file reference not found");
    assert!(RuntimeProviderExecutionPort::should_retry_without_provider_artifact_id(&missing));

    let context_length = ProtocolError::invalid_request("context_length_exceeded");
    assert!(
        !RuntimeProviderExecutionPort::should_retry_without_provider_artifact_id(
            &context_length
        )
    );

    let auth = ProtocolError::new(ProtocolErrorKind::Authentication, "invalid API key");
    assert!(!RuntimeProviderExecutionPort::should_retry_without_provider_artifact_id(&auth));
}

#[test]
fn only_an_unbilled_credential_refusal_signs_in_again() {
    let refused = ProtocolError::new(
        ProtocolErrorKind::Authentication,
        "OpenAI HTTP 401 Unauthorized",
    );
    assert!(RuntimeProviderExecutionPort::is_credential_rejection(
        &refused
    ));

    // The Provider reported usage with the refusal: the attempt is billed
    // and is never repeated.
    let mut billed = ProtocolError::new(ProtocolErrorKind::Authentication, "unauthorized");
    billed.usage = Some(buckyos_api::AiUsage {
        input_tokens: Some(12),
        ..Default::default()
    });
    assert!(!RuntimeProviderExecutionPort::is_credential_rejection(
        &billed
    ));
    billed.usage = Some(buckyos_api::AiUsage::default());
    assert!(!RuntimeProviderExecutionPort::is_credential_rejection(
        &billed
    ));

    for kind in [
        ProtocolErrorKind::ProviderRejected,
        ProtocolErrorKind::Timeout,
        ProtocolErrorKind::InvalidRequest,
        ProtocolErrorKind::Transport,
    ] {
        assert!(!RuntimeProviderExecutionPort::is_credential_rejection(
            &ProtocolError::new(kind, "unauthorized")
        ));
    }
}

#[test]
fn only_credit_and_session_refusals_of_another_aicc_ask_the_sn_again() {
    let credit = ProtocolError::new(
        ProtocolErrorKind::ProviderRejected,
        "upstream AICC: insufficient Credit",
    )
    .with_provider_code(Some("upstream_credit_insufficient".into()));
    let session = ProtocolError::new(ProtocolErrorKind::Authentication, "Invalid token")
        .with_provider_code(Some("upstream_token_refused".into()));
    let zone_aicc = crate::provider::ZONE_AICC_PROVIDER_PROFILE_ID;
    for error in [&credit, &session] {
        assert!(RuntimeProviderExecutionPort::may_have_moved(zone_aicc, error));
        assert!(!RuntimeProviderExecutionPort::may_have_moved("openai", error));
        assert!(!RuntimeProviderExecutionPort::may_have_moved("sn", error));
    }
    for error in [
        ProtocolError::new(ProtocolErrorKind::Timeout, "timed out"),
        ProtocolError::new(ProtocolErrorKind::ProviderRejected, "model not permitted"),
        ProtocolError::invalid_request("bad input"),
    ] {
        assert!(!RuntimeProviderExecutionPort::may_have_moved(zone_aicc, &error));
    }
}

#[test]
fn a_call_to_an_aicc_the_zone_left_fails_as_one_to_retry_not_as_no_credit() {
    use crate::provider::UpstreamRecheck;
    use buckyos_api::SnProviderState;

    assert!(RuntimeProviderExecutionPort::moved_failure(UpstreamRecheck::Unchanged, true).is_none());
    for (recheck, code) in [
        (UpstreamRecheck::Moved, "upstream_moved"),
        (UpstreamRecheck::NotReady(SnProviderState::Switching), "upstream_not_ready"),
        (UpstreamRecheck::NotReady(SnProviderState::Pending), "upstream_not_ready"),
    ] {
        for accepted in [false, true] {
            let failure = RuntimeProviderExecutionPort::moved_failure(recheck, accepted).unwrap();
            assert_eq!(failure.error.provider_code.as_deref(), Some(code));
            assert_eq!(failure.provider_accepted, accepted);
            // Another model may take the request, but it is not sent again
            // to this one: that would repeat it at the new address.
            assert!(failure.retryable && !failure.retry_same_model);
            // Nobody is told to top up, and the caller may send it again.
            assert!(!failure.error.is_balance_exhausted());
            assert!(!failure.error.is_account_exhausted());
            assert_eq!(health_failure_kind(&failure.error), HealthFailureKind::Transient);
            assert!(AiccError::from(failure.error).retriable);
        }
    }
}

#[test]
fn url_fallback_requires_an_explicit_resource_rejection() {
    for error in [
        ProtocolError::invalid_request("input image URL is inaccessible"),
        ProtocolError::new(
            ProtocolErrorKind::ProviderRejected,
            "failed to download source image",
        ),
    ] {
        assert!(RuntimeProviderExecutionPort::should_retry_url_fallback(
            &error
        ));
    }
    assert!(!RuntimeProviderExecutionPort::should_retry_url_fallback(
        &ProtocolError::new(ProtocolErrorKind::Timeout, "image URL timed out")
    ));
    assert!(!RuntimeProviderExecutionPort::should_retry_url_fallback(
        &ProtocolError::new(
            ProtocolErrorKind::ProviderRejected,
            "content policy rejected"
        )
    ));
}

#[test]
fn url_fallback_target_follows_the_protocol_input_form() {
    let public_url = Some("https://zone.example/ndn".to_owned());
    assert_eq!(
        RuntimeProviderExecutionPort::fallback_target_for_input_form(
            ResourceInputForm::UrlOrBytes,
            public_url.clone(),
        ),
        Some(NativeTaskUrlFallbackTarget::Bytes)
    );
    assert_eq!(
        RuntimeProviderExecutionPort::fallback_target_for_input_form(
            ResourceInputForm::UrlOnly,
            public_url.clone(),
        ),
        Some(NativeTaskUrlFallbackTarget::PublicNamedObject {
            base_url: public_url.unwrap(),
        })
    );
    assert_eq!(
        RuntimeProviderExecutionPort::fallback_target_for_input_form(
            ResourceInputForm::UrlOnly,
            None,
        ),
        None
    );
    assert_eq!(
        RuntimeProviderExecutionPort::fallback_target_for_input_form(
            ResourceInputForm::BytesOnly,
            Some("https://zone.example/ndn".to_owned()),
        ),
        None
    );
}

#[test]
fn provider_artifact_origin_comparison_ignores_paths_and_default_ports() {
    assert!(super::inference::same_url_origin(
        "https://dashscope.aliyuncs.com/api/v1/files/a.png?token=x",
        "https://dashscope.aliyuncs.com:443/api/v1"
    ));
    assert!(!super::inference::same_url_origin(
        "https://cdn.example.com/a.png?token=x",
        "https://dashscope.aliyuncs.com/api/v1"
    ));
}

mod pinned_native_task {
    use super::*;
    use crate::protocol::OPENAI_VIDEOS_OPERATION_ID;
    use axum::http::{HeaderMap, Method as HttpMethod, StatusCode, Uri};
    use axum::response::IntoResponse;
    use std::sync::Mutex as StdMutex;

    const OPENAI_VIDEOS_ADAPTER_ID: &str = "openai-videos";
    const INSTANCE: &str = "openai-video";
    const SECRET: &str = "video-secret";

    struct BuiltinInputs(Arc<CatalogSnapshot>);

    #[async_trait]
    impl crate::settings::RuntimeInputs for BuiltinInputs {
        async fn load_catalog(&self) -> Result<Arc<CatalogSnapshot>, crate::error::SettingsError> {
            Ok(self.0.clone())
        }

        async fn reload_local(&self) -> Result<(), crate::error::SettingsError> {
            Ok(())
        }
    }

    struct NoResources;

    #[async_trait]
    impl ResourceStore for NoResources {
        async fn inspect(
            &self,
            _: &ndn_lib::ObjId,
        ) -> Result<crate::resource::StoredFile, ResourceError> {
            Err(ResourceError::new(ResourceFailure::Unavailable, "no resources"))
        }

        async fn read(&self, _: &ndn_lib::ObjId, _: u64) -> Result<Vec<u8>, ResourceError> {
            Err(ResourceError::new(ResourceFailure::Unavailable, "no resources"))
        }

        async fn write_artifact(
            &self,
            _: &[u8],
            _: &ArtifactSpec,
            _: &crate::resource::ArtifactTarget,
        ) -> Result<crate::resource::StoredFile, ResourceError> {
            Err(ResourceError::new(ResourceFailure::Unavailable, "no resources"))
        }
    }

    async fn video_endpoint(models: Arc<StdMutex<Vec<&'static str>>>) -> String {
        let app = axum::Router::new().fallback(
            move |method: HttpMethod, uri: Uri, headers: HeaderMap| {
                let models = models.clone();
                async move {
                    let bearer = format!("Bearer {SECRET}");
                    if headers.get("authorization").and_then(|value| value.to_str().ok())
                        != Some(bearer.as_str())
                    {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    match (method.as_str(), uri.path()) {
                        ("GET", "/v1/models") => {
                            let data: Vec<Value> = models
                                .lock()
                                .unwrap()
                                .iter()
                                .map(|id| json!({"id": id, "object": "model"}))
                                .collect();
                            axum::Json(json!({"object": "list", "data": data})).into_response()
                        }
                        ("GET", "/v1/videos/video_mock_1") => axum::Json(json!({
                            "id": "video_mock_1", "object": "video", "model": "sora-2",
                            "status": "in_progress", "seconds": "4"
                        }))
                        .into_response(),
                        ("GET", "/v1/videos/video_mock_1/content") => {
                            ([("content-type", "video/mp4")], b"mock-video".to_vec()).into_response()
                        }
                        ("DELETE", "/v1/videos/video_mock_1") => {
                            axum::Json(json!({"id": "video_mock_1", "deleted": true})).into_response()
                        }
                        _ => StatusCode::NOT_FOUND.into_response(),
                    }
                }
            },
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        origin
    }

    fn settings(revision: u64, origin: &str, credential_name: Option<&str>) -> SettingsDocument {
        let providers = credential_name
            .map(|name| {
                serde_json::from_value(json!({
                    "provider_instance_name": INSTANCE,
                    "provider_type": "cloud_api",
                    "provider_profile_id": "openai",
                    "base_url": format!("{origin}/v1"),
                    "credentials": {name: {"inline_secret": SECRET}},
                    "auto_sync_models": false
                }))
                .unwrap()
            })
            .into_iter()
            .collect();
        SettingsDocument::new(
            revision,
            AiccSettings {
                providers,
                ..Default::default()
            },
        )
        .unwrap()
    }

    async fn accepted_task(snapshot: &crate::runtime::RuntimeSnapshot) -> PinnedProviderTask {
        let provider = snapshot.providers.get(INSTANCE).unwrap();
        let model = provider
            .inventory
            .models
            .iter()
            .find(|model| model.provider_model_id == "sora-2")
            .unwrap();
        let credential = provider
            .resolve_client_credential(OPENAI_VIDEOS_ADAPTER_ID)
            .await
            .unwrap();
        let reference = provider.config.credential.reference.clone();
        PinnedProviderTask {
            runtime_generation: snapshot.generation,
            origin_provider: model.model_driver_id.clone(),
            origin_model: model.origin_model_id.clone(),
            exact_model: format!("sora-2@{INSTANCE}"),
            provider_model_id: "sora-2".into(),
            provider_instance_name: INSTANCE.into(),
            protocol_adapter_id: OPENAI_VIDEOS_ADAPTER_ID.into(),
            operation: OPENAI_VIDEOS_OPERATION_ID.into(),
            api_type: buckyos_api::ApiType::VideoGenerate,
            remote_task_id: Some("video_mock_1".into()),
            result_artifacts: BTreeMap::new(),
            cancel_supported: true,
            resume: Some(NativeTaskResumeDescriptor {
                base_url: provider.config.base_url.clone(),
                credential: Some(ResumeCredential {
                    fingerprint: credential_fingerprint(&reference),
                    reference,
                    kind: resume_credential_kind(credential.audit().kind),
                    header_name: None,
                }),
                resource_access_context: ResourceAccessContext::new("tenant-a", "alice", "request-a")
                    .unwrap(),
                input_leases: Vec::new(),
                resolved_parameters: BTreeMap::new(),
                output_video_seconds: Some(4),
                request_timeout_ms: 10_000,
                max_poll_duration_ms: 600_000,
                active_poll_elapsed_ms: 0,
                max_request_bytes: 1 << 20,
                max_response_bytes: 1 << 20,
                url_fallback: None,
            }),
            pricing: None,
            pricing_origin: None,
            reported_cost_currency: None,
            charge: None,
            fallback_from: None,
            input_audio_seconds: None,
        }
    }

    fn lost_context_message(result: Result<NativeTaskPoll, NativeTaskResumeError>) -> String {
        match result {
            Err(error) => {
                let error = error.into_aicc_error();
                assert_eq!(error.code, buckyos_api::AiccErrorCode::ProviderError);
                assert!(!error.retriable);
                error.message
            }
            Ok(_) => panic!("the task resumed without its pinned context"),
        }
    }

    #[tokio::test]
    async fn an_accepted_task_finishes_after_its_model_leaves_the_inventory() {
        let models = Arc::new(StdMutex::new(vec!["sora-2", "sora-2-pro"]));
        let origin = video_endpoint(models.clone()).await;
        let catalog = crate::settings::MetadataSources {
            builtin: crate::settings::load_builtin_metadata().unwrap(),
            ..Default::default()
        }
        .build_snapshot(crate::settings::BUILTIN_CATALOG_REVISION_SEQ, &Default::default())
        .unwrap();
        let codecs = builtin_provider_registry(&catalog).unwrap().codecs();
        let storage = Arc::new(
            AiccStorage::open("sqlite::memory:", buckyos_api::RdbBackend::Sqlite)
                .await
                .unwrap(),
        );
        let runtime = RuntimeState::bootstrap(
            settings(1, &origin, Some("api_token")),
            Arc::new(BuiltinInputs(catalog)),
            Arc::new(ServiceRuntimeFactory::new(storage.clone(), Arc::new(AiccEventLog::default()))),
        )
        .await
        .unwrap();
        let port = RuntimeProviderExecutionPort::new(
            runtime.clone(),
            codecs,
            Arc::new(NoResources),
            Arc::new(ReqwestUrlResourceFetcher::new().unwrap()),
            storage,
            Arc::new(ModelHealthRegistry::default()),
        );
        let task = accepted_task(&*runtime.capture().await).await;

        models.lock().unwrap().retain(|id| *id != "sora-2");
        let delisted = runtime.refresh_provider(INSTANCE).await.unwrap();
        let inventory = &delisted.providers.get(INSTANCE).unwrap().inventory.models;
        assert!(inventory.iter().all(|model| model.provider_model_id != "sora-2"));
        assert!(inventory.iter().any(|model| model.provider_model_id == "sora-2-pro"));
        assert!(delisted.generation > task.runtime_generation);

        let cancellation = crate::protocol::cancellation_pair().1;
        assert!(matches!(
            port.poll_native(&task, cancellation).await,
            Ok(NativeTaskPoll::Pending(crate::protocol::NativeTaskState::Running, _, _))
        ));
        match port.native_request(&task, NativeTaskOperation::Result, None).await {
            Ok(NativeTaskOutput::Result(output)) => assert_eq!(output.artifacts.len(), 1),
            Ok(_) => panic!("the result request returned another operation's output"),
            Err(error) => panic!("{}", error.into_aicc_error().message),
        }
        assert!(port.cancel_native(&task).await.unwrap());

        let renamed = runtime
            .prepare_reload(settings(2, &origin, Some("api_key")))
            .await
            .unwrap();
        renamed.publish().await;
        assert_eq!(
            lost_context_message(port.poll_native(&task, crate::protocol::cancellation_pair().1).await),
            "Provider credential differs from the one the native task was accepted with"
        );

        let removed = runtime.prepare_reload(settings(3, &origin, None)).await.unwrap();
        removed.publish().await;
        assert_eq!(
            lost_context_message(port.poll_native(&task, crate::protocol::cancellation_pair().1).await),
            "Provider instance that accepted the native task no longer exists"
        );

        let mut unresumable = task.clone();
        unresumable.resume = None;
        assert_eq!(
            lost_context_message(port.poll_native(&unresumable, crate::protocol::cancellation_pair().1).await),
            "native task binding has no usable resume context"
        );
        runtime.shutdown().await;
    }
}
