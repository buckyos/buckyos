use super::*;
#[test]
fn a_reported_cost_is_only_a_non_negative_number_and_never_a_settled_cost() {
    let usage = decode_usage(Some(&serde_json::json!({"prompt_tokens":1,"completion_tokens":1,"total_tokens":2,"cost":0.5})))
        .unwrap()
        .unwrap();
    assert_eq!(usage.reported_cost, Some(0.5));
    assert!(usage.cost.is_none());
    for value in [
        serde_json::json!({"prompt_tokens":1,"completion_tokens":1,"total_tokens":2,"cost":-1}),
        serde_json::json!({"prompt_tokens":1,"completion_tokens":1,"total_tokens":2,"cost":{"amount":1,"currency":"USD"}}),
    ] {
        let usage = decode_usage(Some(&value)).unwrap().unwrap();
        assert!(usage.reported_cost.is_none() && usage.cost.is_none());
    }
}

#[tokio::test]
async fn audio_chat_transcribes_bytes_and_preserves_usage() {
    let registry = crate::protocol::builtin_codecs_for_test();
    let codec = registry
        .codec(
            OPENAI_CHAT_COMPLETIONS_ADAPTER_ID,
            OPENAI_CHAT_COMPLETIONS_OPERATION_ID,
            ApiType::AudioSpeechRecognition,
        )
        .unwrap();
    let mut context = crate::protocol::CodecContext {
        state_namespace: None,
        base_url: "https://sn.example/api/v1/ai".into(),
        state_coordinate: buckyos_api::ProviderStateCoordinate {
            provider_profile_id: "sn".into(),
            adapter_type: OPENAI_CHAT_COMPLETIONS_ADAPTER_ID.into(),
            origin_provider: "mistral".into(),
            origin_model: "voxtral-small-24b-2507".into(),
        },
        credential: Some(
            crate::protocol::ResolvedCredential::bearer("secret://sn", "secret").unwrap(),
        ),
        resources: BTreeMap::new(),
        limits: crate::protocol::CodecLimits {
            request_timeout: std::time::Duration::from_secs(30),
            max_request_bytes: 1024 * 1024,
            max_response_bytes: 1024 * 1024,
        },
    };
    let audio = buckyos_api::ResourceRef::base64("audio/wav".into(), "UklGRm1vY2s=".into());
    context.resources.insert(
        crate::resource::ResourceKey::from_ref(&audio).into_string(),
        crate::protocol::MaterializedResource::new(
            bytes::Bytes::from_static(b"RIFFmock"),
            "audio/wav",
            None,
        )
        .unwrap(),
    );
    let mut request =
        buckyos_api::AudioSpeechRecognitionRequest::new("voxtral-small-24b-2507@sn", audio);
    request.timestamps = Some("none".into());
    let input = crate::protocol::CodecInput {
        canonical_request: AiccCall::AudioSpeechRecognition(request),
        resolved_parameters: BTreeMap::from([(
            "provider_model_id".into(),
            serde_json::json!("voxtral-small-24b-2507"),
        )]),
    };
    let wire = codec
        .encode(&CodecCall {
            api_type: ApiType::AudioSpeechRecognition,
            input: &input,
            context: &context,
        })
        .unwrap();
    assert_eq!(wire.url, "https://sn.example/api/v1/ai/chat/completions");
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON audio chat")
    };
    assert_eq!(
        body["messages"][0]["content"][0],
        serde_json::json!({"type":"input_audio","input_audio":{"data":"UklGRm1vY2s=","format":"wav"}})
    );
    let mut reasoning_input = crate::protocol::CodecInput {
        canonical_request: input.canonical_request.clone(),
        resolved_parameters: input.resolved_parameters.clone(),
    };
    reasoning_input.resolved_parameters.insert(
        "provider_model_id".into(),
        serde_json::json!("gemini-4-argon"),
    );
    reasoning_input
        .resolved_parameters
        .insert("reasoning".into(), serde_json::json!({"effort":"high"}));
    let wire = codec
        .encode(&CodecCall {
            api_type: ApiType::AudioSpeechRecognition,
            input: &reasoning_input,
            context: &context,
        })
        .unwrap();
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON audio chat")
    };
    assert_eq!(body["model"], "gemini-4-argon");
    assert_eq!(body["reasoning"], serde_json::json!({"effort":"high"}));
    reasoning_input
        .resolved_parameters
        .insert("reasoning".into(), serde_json::json!("high"));
    assert!(codec
        .encode(&CodecCall {
            api_type: ApiType::AudioSpeechRecognition,
            input: &reasoning_input,
            context: &context,
        })
        .is_err());
    reasoning_input.resolved_parameters.remove("reasoning");
    reasoning_input
        .resolved_parameters
        .insert("messages".into(), serde_json::json!([]));
    assert!(codec
        .encode(&CodecCall {
            api_type: ApiType::AudioSpeechRecognition,
            input: &reasoning_input,
            context: &context,
        })
        .is_err());
    let response = HttpResponse {status: reqwest::StatusCode::OK, headers: reqwest::header::HeaderMap::new(),
        body: bytes::Bytes::from_static(br#"{"id":"chat_1","object":"chat.completion","model":"voxtral-small-24b-2507","choices":[{"index":0,"message":{"role":"assistant","content":"A spoken sentence."},"finish_reason":"stop"}],"usage":{"prompt_tokens":4,"completion_tokens":3,"total_tokens":7}}"#),
        request_id:"audio-chat-test".into(), retry_after:None};
    let mut failure = response.clone();
    failure.status = reqwest::StatusCode::UNAUTHORIZED;
    failure.body = bytes::Bytes::from_static(
        br#"{"code":"unauthorized","message":"invalid or missing credentials"}"#,
    );
    assert_eq!(
        codec
            .decode(failure)
            .await
            .unwrap_err()
            .provider_code
            .as_deref(),
        Some("unauthorized")
    );
    let ProtocolExecution::Immediate(output) = codec.decode(response).await.unwrap() else {
        panic!("expected transcript")
    };
    assert_eq!(output.value["text"], "A spoken sentence.");
    assert_eq!(output.usage.unwrap().total_tokens, Some(7));
    context.credential = None;
    assert!(codec
        .encode(&CodecCall {
            api_type: ApiType::AudioSpeechRecognition,
            input: &input,
            context: &context
        })
        .is_err());
}
