use super::*;
use serde_json::json;
fn pin(price: serde_json::Value) -> PinnedPricingSnapshot {
    PinnedPricingSnapshot::from_pricing(
        &serde_json::from_value(price).unwrap(),
        None,
        std::time::SystemTime::now(),
    )
    .unwrap()
    .unwrap()
}
#[test]
fn tiers_only_prices_bill_actual_usage() {
    let pricing = pin(
        json!({"currency":"CNY","tiers":{"dimension":"input_tokens","steps":[
            {"up_to":100,"input_token":1.0,"output_token":2.0},
            {"input_token":3.0,"output_token":4.0}
        ]}}),
    );
    for (input, expected) in [(99, 119.0), (100, 340.0)] {
        let usage = AiUsage {
            input_tokens: Some(input),
            output_tokens: Some(10),
            ..Default::default()
        };
        assert_eq!(pricing.completion_cost(&usage).unwrap().amount, expected);
    }
}

#[test]
fn missing_prices_missing_usage_and_uncovered_tiers_never_become_free() {
    let mut usage = AiUsage {
        input_tokens: Some(100),
        output_tokens: Some(10),
        ..Default::default()
    };
    let input_only = pin(json!({"currency":"USD","input_token":1.0}));
    assert!(input_only.completion_cost(&usage).is_none());
    usage.output_tokens = None;
    assert!(input_only.completion_cost(&usage).is_none());
    usage.output_tokens = Some(0);
    assert_eq!(input_only.completion_cost(&usage).unwrap().amount, 100.0);
    // Cache reads without a cache rate are input; writes, dearer than
    // input, have no such fallback.
    usage.cache_read_input_tokens = Some(10);
    assert_eq!(input_only.completion_cost(&usage).unwrap().amount, 100.0);
    usage.cache_read_input_tokens = None;
    usage.cache_write_input_tokens = Some(10);
    assert!(input_only.completion_cost(&usage).is_none());
    usage.cache_write_input_tokens = None;
    let tiered = pin(
        json!({"currency":"USD","input_token":1.0,"output_token":1.0,"tiers":{"dimension":"input_tokens","steps":[{"up_to":100,"input_token":0.5}]}}),
    );
    assert!(tiered.completion_cost(&usage).is_none());
    usage.input_tokens = Some(99);
    assert_eq!(tiered.completion_cost(&usage).unwrap().amount, 49.5);
}
#[test]
fn multimodal_dimensions_are_charged_separately_and_not_twice() {
    let usage = AiUsage {
        input_tokens: Some(100),
        output_tokens: Some(50),
        audio_input_tokens: Some(20),
        image_input_tokens: Some(30),
        audio_output_tokens: Some(10),
        image_output_tokens: Some(20),
        ..Default::default()
    };
    let price = json!({"currency":"USD","input_token":1.0,"output_token":2.0,"audio_input_token":3.0,"image_input_token":4.0,"audio_output_token":5.0,"image_output_token":6.0});
    assert_eq!(
        pin(price.clone()).completion_cost(&usage).unwrap().amount,
        440.0
    );
    let mut missing = price;
    missing.as_object_mut().unwrap().remove("audio_input_token");
    assert!(pin(missing).completion_cost(&usage).is_none());
}
#[test]
fn flat_input_prices_include_images_and_cached_images_once() {
    let price = pin(json!({
        "currency":"USD", "input_token":0.15, "cache_input_token":0.003, "output_token":0.60
    }));
    for (images, cached, expected) in [(0, 0, 21.0), (80, 0, 21.0), (80, 50, 13.65)] {
        let usage = AiUsage {
            input_tokens: Some(100),
            output_tokens: Some(10),
            image_input_tokens: Some(images),
            cache_read_input_tokens: Some(cached),
            ..Default::default()
        };
        assert!((price.completion_cost(&usage).unwrap().amount - expected).abs() < 1e-10);
    }
    let impossible = AiUsage {
        input_tokens: Some(100),
        output_tokens: Some(10),
        image_input_tokens: Some(101),
        ..Default::default()
    };
    assert!(price.completion_cost(&impossible).is_none());
}

#[test]
fn self_reported_cost_requires_declared_currency() {
    let mut binding: PinnedProviderTask=serde_json::from_value(json!({"runtime_generation":1,"origin_provider":"test","origin_model":"m","exact_model":"m@p","provider_model_id":"m","provider_instance_name":"p","protocol_adapter_id":"openai-responses","operation":"responses.create","api_type":"llm","remote_task_id":null,"result_artifacts":{},"cancel_supported":false,"resume":null,"pricing":null,"reported_cost_currency":null})).unwrap();
    let usage = AiUsage {
        reported_cost: Some(0.25),
        ..Default::default()
    };
    assert!(binding.completion_cost(&usage).is_none());
    binding.reported_cost_currency = Some("CNY".into());
    assert_eq!(
        binding.completion_cost(&usage),
        Some(AiCost {
            amount: 0.25,
            currency: "CNY".into()
        })
    );
}

use super::tests::call;
use buckyos_api::AiccCall;

fn speech_call(audio: &[u8]) -> ResolvedProviderCall {
    let source = buckyos_api::ResourceRef::base64("audio/wav".into(), "AA==".into());
    let mut call = call("asr");
    call.api_type = ApiType::AudioSpeechRecognition;
    call.input.canonical_request = AiccCall::AudioSpeechRecognition(
        buckyos_api::AudioSpeechRecognitionRequest::new("model@asr", source.clone()),
    );
    call.context.resources.insert(
        crate::resource::ResourceKey::from_ref(&source).into_string(),
        crate::protocol::MaterializedResource::new(audio.to_vec(), "audio/wav", None).unwrap(),
    );
    call
}

#[test]
fn speech_input_length_fills_a_missing_duration_and_never_overrides_the_provider() {
    const WAV: &[u8] =
        include_bytes!("../../../../../test/jarvis_media_dv/assets/audio_speech.wav");
    let measured = crate::media::probe(WAV).unwrap().duration_seconds.unwrap();
    let binding = PinnedProviderTask::from_call(1, &speech_call(WAV)).unwrap();
    assert_eq!(binding.input_audio_seconds, Some(measured));

    let mut output = ProtocolOutput {
        value: json!({"text": "hello"}),
        usage: Some(AiUsage::request_units(1)),
        artifacts: Vec::new(),
    };
    binding.fill_measured_usage(&mut output);
    assert_eq!(output.usage.as_ref().unwrap().audio_seconds, Some(measured));
    let pricing = PinnedPricingSnapshot::from_pricing(
        &serde_json::from_value(json!({"currency":"USD","unit":"audio_second","amount":0.01}))
            .unwrap(),
        None,
        std::time::SystemTime::now(),
    )
    .unwrap()
    .unwrap();
    assert!(
        (pricing.completion_cost(output.usage.as_ref().unwrap()).unwrap().amount
            - measured * 0.01)
            .abs()
            < 1e-12
    );

    output.usage.as_mut().unwrap().audio_seconds = Some(2.5);
    binding.fill_measured_usage(&mut output);
    assert_eq!(output.usage.unwrap().audio_seconds, Some(2.5));

    let mut bare = ProtocolOutput {
        value: json!({"text": "hello"}),
        usage: None,
        artifacts: Vec::new(),
    };
    binding.fill_measured_usage(&mut bare);
    assert_eq!(bare.usage.unwrap().audio_seconds, Some(measured));

    assert_eq!(
        PinnedProviderTask::from_call(1, &speech_call(b"not audio"))
            .unwrap()
            .input_audio_seconds,
        None
    );
    assert_eq!(
        PinnedProviderTask::from_call(1, &call("llm"))
            .unwrap()
            .input_audio_seconds,
        None
    );
}

/// OpenRouter's image endpoint answering with `usage.cost` (or not).
async fn openrouter_image_usage(cost: Option<f64>) -> AiUsage {
    let mut usage = json!({"prompt_tokens": 1000, "completion_tokens": 2000, "total_tokens": 3000});
    if let Some(cost) = cost {
        usage["cost"] = json!(cost);
    }
    let body = json!({"data": [{"b64_json": "aW1hZ2U=", "media_type": "image/png"}], "usage": usage});
    let codec = crate::protocol::builtin_codecs_for_test()
        .codec(
            "openrouter-native",
            crate::protocol::OPENROUTER_IMAGES_OPERATION_ID,
            ApiType::ImageTextToImage,
        )
        .unwrap();
    let response = crate::protocol::HttpResponse {
        status: reqwest::StatusCode::OK,
        headers: reqwest::header::HeaderMap::new(),
        body: bytes::Bytes::from(serde_json::to_vec(&body).unwrap()),
        request_id: "openrouter-image".into(),
        retry_after: None,
    };
    let crate::protocol::ProtocolExecution::Immediate(output) =
        codec.decode(response).await.unwrap()
    else {
        panic!("expected an immediate image result")
    };
    output.usage.unwrap()
}

/// The Credit charged for an OpenRouter image under `prices`, following
/// the admission order: a price list entry, else the Provider's cost.
fn openrouter_image_credit(
    prices: &crate::policy::PriceList,
    binding: &PinnedProviderTask,
    usage: &AiUsage,
) -> (i64, buckyos_api::CreditChargeStatus) {
    use crate::policy::pricing::PinnedCreditKind;
    let model = crate::policy::InventoryModel {
        exact_model: "google/gemini-3-pro-image@openrouter".into(),
        provider_instance_name: "openrouter".into(),
        provider_model_id: "google/gemini-3-pro-image".into(),
        variant: None,
        model_driver_id: "gemini".into(),
        origin_model_id: "gemini-3-pro-image".into(),
        provider_cost: binding
            .reported_cost_currency
            .clone()
            .map(|currency| crate::policy::ProviderCostInfo {
                currency,
                zero: false,
            }),
    };
    let kind = match prices.unit_price(&model) {
        crate::policy::UnitPrice::Credit { entry, .. } => PinnedCreditKind::Credit {
            entry_key: entry.entry_key.clone(),
            snapshot: PinnedPricingSnapshot::from_pricing(
                &entry.pricing,
                None,
                std::time::SystemTime::now(),
            )
            .unwrap()
            .unwrap(),
        },
        crate::policy::UnitPrice::ProviderCost { currency, rate } => {
            PinnedCreditKind::ProviderCost {
                currency,
                rate,
                provider_pricing: None,
            }
        }
        crate::policy::UnitPrice::None => PinnedCreditKind::Unpriced,
    };
    crate::policy::PinnedCreditPrice {
        kind,
        provider_coefficient: 1.0,
        model_coefficient: 1.0,
    }
    .charge(usage, binding.completion_cost(usage).as_ref())
}

#[tokio::test]
async fn provider_reported_costs_become_credit_unless_a_price_entry_or_no_cost_says_otherwise() {
    use buckyos_api::CreditChargeStatus;
    let catalog = crate::settings::MetadataSources {
        builtin: crate::settings::load_builtin_metadata().unwrap(),
        ..Default::default()
    }
    .build_snapshot(
        crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
        &crate::catalog::CatalogBuildOptions::default(),
    )
    .unwrap();
    let declared = catalog
        .provider_rules("openrouter")
        .and_then(|rules| rules.reported_cost.as_ref())
        .and_then(|policy| policy.currency_for("https://openrouter.ai/api/v1"));
    assert_eq!(declared.as_deref(), Some("USD"));
    let mut call = call("openrouter");
    call.reported_cost_currency = declared;
    let binding = PinnedProviderTask::from_call(1, &call).unwrap();
    let mut prices = crate::policy::PriceList::default();
    prices.credit_rates.insert("USD".into(), 100.0);

    let reported = openrouter_image_usage(Some(0.04)).await;
    assert_eq!(reported.reported_cost, Some(0.04));
    assert!(reported.cost.is_none());
    assert_eq!(
        openrouter_image_credit(&prices, &binding, &reported),
        (4_000_000, CreditChargeStatus::Charged)
    );

    let mut with_entry = prices.clone();
    let entry = crate::policy::pricing::StoredPrice {
        entry_key: "model:gemini:gemini-3-pro-image".into(),
        pricing: crate::policy::pricing::pricing_from_api(&json!({"unit": "image", "amount": 2}))
            .unwrap(),
        note: None,
        updated_by: "admin".into(),
        updated_at_ms: 0,
    };
    with_entry.entries.insert(entry.entry_key.clone(), entry);
    assert_eq!(
        openrouter_image_credit(&with_entry, &binding, &reported),
        (2_000_000, CreditChargeStatus::Charged)
    );

    let unreported = openrouter_image_usage(None).await;
    assert!(unreported.reported_cost.is_none());
    assert_eq!(
        openrouter_image_credit(&prices, &binding, &unreported),
        (0, CreditChargeStatus::Unpriced)
    );
    let mut token_priced = binding.clone();
    token_priced.pricing = PinnedPricingSnapshot::from_pricing(
        &serde_json::from_value(
            json!({"currency": "USD", "input_token": 0.000001, "output_token": 0.000002}),
        )
        .unwrap(),
        None,
        std::time::SystemTime::now(),
    )
    .unwrap();
    assert_eq!(
        openrouter_image_credit(&prices, &token_priced, &unreported),
        (500_000, CreditChargeStatus::Charged)
    );
}
