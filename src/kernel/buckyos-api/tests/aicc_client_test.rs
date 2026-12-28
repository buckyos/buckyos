use buckyos_api::{
    AiMessage, AiMethodStatus, AiRole, AiccError, AiccErrorCode, AiccExecutionMode,
    LlmChatInvokeRequest, LlmChatInvokeResponse, ProviderAddRequest, ProviderClientCredential,
    ProviderCredentialKind, ProviderCredentials, ProviderInstanceType, ProviderProtocolAdapter,
    ProviderUpdateRequest,
};
use serde_json::{json, Value};

#[test]
fn llm_request_uses_canonical_schema_and_round_trips() {
    let mut request = LlmChatInvokeRequest::new(
        "gpt-test@provider-main",
        vec![AiMessage::text(AiRole::User, "hello")],
    );
    request.trace_id = Some("trace-1".to_owned());
    request.execution_mode = AiccExecutionMode::Stream;
    request.max_output_tokens = Some(32);
    request.idempotency_key = Some("idem-1".to_owned());

    let value = serde_json::to_value(&request).unwrap();
    assert_eq!(value["exact_model"], "gpt-test@provider-main");
    assert_eq!(value["execution_mode"], "stream");
    assert!(value.get("stream").is_none());
    assert!(value.get("model").is_none());
    assert!(value.get("payload").is_none());
    assert_eq!(LlmChatInvokeRequest::from_json(value).unwrap(), request);

    assert!(LlmChatInvokeRequest::from_json(json!({
        "exact_model": "gpt-test@provider-main",
        "messages": [],
        "stream": true
    }))
    .is_err());
}

#[test]
fn llm_response_preserves_success_and_failure_payloads() {
    let success: LlmChatInvokeResponse = serde_json::from_value(json!({
        "task_id": "task-1",
        "status": "succeeded",
        "message": {
            "role": "assistant",
            "content": [{"type": "text", "text": "done"}]
        },
        "usage": {"input_tokens": 4, "output_tokens": 2, "total_tokens": 6}
    }))
    .unwrap();
    assert_eq!(success.status, AiMethodStatus::Succeeded);
    assert_eq!(success.message.unwrap().text_content(), "done");

    let failure: LlmChatInvokeResponse = serde_json::from_value(json!({
        "task_id": "task-2",
        "status": "failed",
        "error": {
            "code": "provider_start_failed",
            "message": "provider rejected request",
            "provider_code": "rate_limit_exceeded",
            "retriable": true,
            "details": {"status": 429}
        }
    }))
    .unwrap();
    let value = serde_json::to_value(failure).unwrap();
    assert_eq!(value["error"]["code"], "provider_start_failed");
    assert_eq!(value["error"]["provider_code"], "rate_limit_exceeded");
    assert_eq!(value["error"]["retriable"], true);
}

#[test]
fn aicc_errors_round_trip_through_krpc() {
    for code in [
        AiccErrorCode::InvalidRequest,
        AiccErrorCode::InvalidMethod,
        AiccErrorCode::SchemaValidationFailed,
        AiccErrorCode::UnsupportedOperation,
        AiccErrorCode::UnsupportedExecutionMode,
        AiccErrorCode::InvalidModelName,
        AiccErrorCode::PolicyDenied,
        AiccErrorCode::ProviderStartFailed,
        AiccErrorCode::Timeout,
        AiccErrorCode::BudgetExceeded,
        AiccErrorCode::InternalError,
    ] {
        let mut expected = AiccError::new(code, format!("{} message", code.as_str()));
        expected.provider_code = Some("provider-code".to_owned());
        expected.retriable = matches!(
            code,
            AiccErrorCode::ProviderStartFailed | AiccErrorCode::Timeout
        );
        expected.details = Some(json!({"attempt": 2}));

        assert_eq!(
            AiccError::from_krpc_error(&expected.to_krpc_error()),
            Some(expected)
        );
    }
}

#[test]
fn provider_add_accepts_only_the_current_credential_source_schema() {
    let mut request = ProviderAddRequest::new(
        "t15-openai",
        ProviderInstanceType::CloudApi,
        "openai",
        "http://127.0.0.1:18081/v1",
        serde_json::from_value(json!({"api_token": {"inline_secret": "mock-secret"}})).unwrap(),
    );
    request.protocol_adapters = vec![
        ProviderProtocolAdapter::new("openai-responses"),
        ProviderProtocolAdapter {
            id: "claude-messages".to_owned(),
            base_url: Some("{origin}".to_owned()),
            credential: Some(ProviderClientCredential {
                kind: ProviderCredentialKind::Bearer,
                header_name: None,
            }),
        },
    ];
    request.auto_sync_models = Some(true);

    let value = serde_json::to_value(&request).unwrap();
    assert_eq!(value["base_url"], "http://127.0.0.1:18081/v1");
    assert_eq!(
        value["protocol_adapters"],
        json!([
            {"id": "openai-responses"},
            {"id": "claude-messages", "base_url": "{origin}", "credential": {"kind": "bearer"}}
        ])
    );
    assert_eq!(ProviderAddRequest::from_json(value).unwrap(), request);
    let mut legacy = serde_json::to_value(&request).unwrap();
    legacy["protocol_adapter_id"] = json!("openai-responses");
    assert!(ProviderAddRequest::from_json(legacy).is_err());
    for field in ["protocol_adapters", "protocol_adapter_id", "protocol_family_id"] {
        let mut update = serde_json::to_value(ProviderUpdateRequest::new("t15-openai", 1)).unwrap();
        update[field] = json!("openai-responses");
        assert!(ProviderUpdateRequest::from_json(update).is_err(), "{field}");
    }
    for credential in [
        json!({"inline_secret": "mock-secret"}),
        json!({"secret_ref": "vault://aicc/openai"}),
        json!({"runtime_ref": "runtime://device-jwt"}),
    ] {
        let credentials: ProviderCredentials =
            serde_json::from_value(json!({"credential": credential})).unwrap();
        assert_eq!(
            serde_json::from_value::<ProviderCredentials>(
                serde_json::to_value(&credentials).unwrap()
            )
            .unwrap(),
            credentials
        );
        assert!(!format!("{credentials:?}").contains("mock-secret"));
        assert!(!format!("{credentials:?}").contains("vault://"));
        assert!(!format!("{credentials:?}").contains("runtime://"));
    }
    for invalid in [
        json!({"credential": {"locked": "legacy"}}),
        json!({"credential": "plaintext"}),
        json!({"credential": {"inline_secret": "secret", "runtime_ref": "runtime://x"}}),
    ] {
        assert!(serde_json::from_value::<ProviderCredentials>(invalid).is_err());
    }
    assert!(ProviderAddRequest::from_json(json!({
        "provider_instance_name": "t15-openai",
        "provider_type": "cloud_api",
        "provider_profile_id": "openai",
        "endpoint": "http://127.0.0.1:18081/v1",
        "credentials": Value::Null,
        "enabled": true
    }))
    .is_err());
}

#[test]
fn protocol_adapter_view_accepts_optional_and_future_catalog_fields() {
    let mut value = json!({"protocol_family_id":"openai", "protocol_adapter_id":"openai-responses",
        "interface_generation":"responses", "status":"stable", "default_base_url":"{base}",
        "probe":{"base_url":"{base}","path":"responses"}, "future_field":true});
    let view: buckyos_api::ProtocolAdapterView = serde_json::from_value(value.clone()).unwrap();
    assert!(!view.custom_provider_selectable);
    assert_eq!(view.probe.unwrap().path, "responses");
    value["custom_provider_selectable"] = json!(true);
    let view: buckyos_api::ProtocolAdapterView = serde_json::from_value(value).unwrap();
    assert!(view.custom_provider_selectable);
}
