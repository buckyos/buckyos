use super::super::tests::{
    api_key, body_bytes, json_body, json_headers, multipart, send, FakeAicc, NOW_MS,
};
use super::*;
use buckyos_api::{
    ai_methods, AiccError, AiccErrorCode, AudioSpeechRecognitionRequest, AudioTextToSpeechRequest,
    ImageInpaintRequest, ImageToImageRequest, TextToImageInvokeRequest, VoiceGender, VoiceStyle,
};
use http::{Method, StatusCode};
use serde_json::json;

const IMAGE_MODEL: &str = "gpt-image-1@openai-main";
const GENERATIONS: &str = "/kapi/aicc/openai/v1/images/generations";
const EDITS: &str = "/kapi/aicc/openai/v1/images/edits";
const SPEECH: &str = "/kapi/aicc/openai/v1/audio/speech";
const TRANSCRIPTIONS: &str = "/kapi/aicc/openai/v1/audio/transcriptions";
const OBJ: &str = "cyfile:010203";

fn image_result(fake: &FakeAicc, method: &str) {
    fake.add_output(OBJ, "image/png", b"PNGDATA");
    fake.respond(
        method,
        json!({
            "task_id": "img-1",
            "status": "succeeded",
            "images": [{"kind": "named_object", "obj_id": OBJ}],
            "usage": {"input_tokens": 50, "output_tokens": 200, "image_input_tokens": 20}
        }),
    );
}

fn assert_400(reply: &ServerReply, param: &str, code: &str) {
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{:?}", reply.body);
    assert_eq!(reply.json()["error"]["param"], param, "{:?}", reply.body);
    assert_eq!(reply.json()["error"]["code"], code, "{:?}", reply.body);
}

#[tokio::test]
async fn image_generation_maps_the_request_and_returns_base64() {
    let fake = FakeAicc::default();
    image_result(&fake, ai_methods::IMAGES_GENERATE);
    let reply = send(
        &fake,
        Method::POST,
        GENERATIONS,
        &json_headers(),
        &json_body(json!({
            "model": IMAGE_MODEL, "prompt": "a fox", "n": 1, "size": "1024*1024",
            "quality": "high", "style": "vivid", "output_format": "png",
            "response_format": "b64_json", "background": "auto", "moderation": "auto",
            "output_compression": 100, "stream": false, "user": "u-1"
        })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(
        reply.json(),
        &json!({
            "created": NOW_MS / 1000,
            "data": [{"b64_json": "UE5HREFUQQ=="}],
            "output_format": "png",
            "usage": {
                "input_tokens": 50, "output_tokens": 200, "total_tokens": 250,
                "input_tokens_details": {"image_tokens": 20, "text_tokens": 30}
            }
        })
    );
    let calls = fake.requests::<TextToImageInvokeRequest>(ai_methods::IMAGES_GENERATE);
    let (request, token) = &calls[0];
    assert_eq!(token.as_deref(), Some(api_key().as_str()));
    assert_eq!(request.exact_model, IMAGE_MODEL);
    assert_eq!(request.prompt, "a fox");
    assert_eq!(request.n, Some(1));
    // Normalized the way kRPC does.
    assert_eq!(request.size.as_deref(), Some("1024x1024"));
    assert_eq!(request.quality.as_deref(), Some("high"));
    assert_eq!(request.style.as_deref(), Some("vivid"));
    assert_eq!(
        request.output.as_ref().unwrap().media_type.as_deref(),
        Some("image/png")
    );
}

#[tokio::test]
async fn image_generation_refuses_what_it_cannot_honour() {
    let fake = FakeAicc::default();
    let base = || json!({"model": IMAGE_MODEL, "prompt": "a fox"});
    let with = |key: &str, value: Value| {
        let mut body = base();
        body[key] = value;
        json_body(body)
    };
    for (body, param, code) in [
        (
            with("response_format", json!("url")),
            "response_format",
            "unsupported_value",
        ),
        (
            with("background", json!("transparent")),
            "background",
            "unsupported_value",
        ),
        (
            with("output_compression", json!(80)),
            "output_compression",
            "unsupported_value",
        ),
        (
            with("output_format", json!("gif")),
            "output_format",
            "unsupported_value",
        ),
        (with("svg", json!({})), "svg", "unsupported_parameter"),
        (
            with("negative_prompt", json!("x")),
            "negative_prompt",
            "unknown_parameter",
        ),
        (with("n", json!(11)), "n", "invalid_value"),
        (
            with("stream", json!(true)),
            "stream",
            "stream_not_supported",
        ),
        (with("user", json!(7)), "user", "invalid_type"),
    ] {
        let reply = send(&fake, Method::POST, GENERATIONS, &json_headers(), &body).await;
        assert_400(&reply, param, code);
    }
    let reply = send(
        &fake,
        Method::POST,
        GENERATIONS,
        &json_headers(),
        &json_body(json!({"model": "image.txt2img", "prompt": "a fox"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(fake.call_count(), 0);
}

#[tokio::test]
async fn image_edits_without_a_mask_are_img2img_with_every_image() {
    let fake = FakeAicc::default();
    image_result(&fake, ai_methods::IMAGE_IMG2IMG);
    let (headers, body) = multipart(&[
        ("model", None, IMAGE_MODEL.as_bytes()),
        ("prompt", None, b"make it night"),
        ("image[]", Some(("a.png", "image/png")), b"first"),
        (
            "image[]",
            Some(("b.jpg", "application/octet-stream")),
            b"second",
        ),
        ("quality", None, b"high"),
        ("size", None, b"1536x1024"),
        ("n", None, b"1"),
    ]);
    let reply = send(&fake, Method::POST, EDITS, &headers, &body).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(reply.json()["data"][0]["b64_json"], "UE5HREFUQQ==");
    let (request, _) = fake
        .requests::<ImageToImageRequest>(ai_methods::IMAGE_IMG2IMG)
        .remove(0);
    assert_eq!(request.prompt, "make it night");
    assert_eq!(
        request.images,
        vec![
            ResourceRef::base64("image/png".into(), STANDARD.encode("first")),
            ResourceRef::base64("image/jpeg".into(), STANDARD.encode("second")),
        ]
    );
    assert_eq!(request.quality.as_deref(), Some("high"));
    assert_eq!(request.output.unwrap().size.as_deref(), Some("1536x1024"));
}

#[tokio::test]
async fn image_edits_with_a_mask_are_inpainting_of_one_image() {
    let fake = FakeAicc::default();
    image_result(&fake, ai_methods::IMAGE_INPAINT);
    let (headers, body) = multipart(&[
        ("model", None, IMAGE_MODEL.as_bytes()),
        ("prompt", None, b"add a hat"),
        ("image", Some(("a.png", "image/png")), b"photo"),
        ("mask", Some(("m.png", "image/png")), b"mask"),
        ("quality", None, b"auto"),
    ]);
    let reply = send(&fake, Method::POST, EDITS, &headers, &body).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    let (request, _) = fake
        .requests::<ImageInpaintRequest>(ai_methods::IMAGE_INPAINT)
        .remove(0);
    assert_eq!(
        request.image,
        ResourceRef::base64("image/png".into(), STANDARD.encode("photo"))
    );
    assert_eq!(
        request.mask,
        ResourceRef::base64("image/png".into(), STANDARD.encode("mask"))
    );
    assert_eq!(
        request.mask_semantics,
        Some(MaskSemantics::AlphaZeroIsEditArea)
    );

    for (parts, param, code) in [
        (
            vec![
                ("image[]", Some(("a.png", "image/png")), &b"1"[..]),
                ("image[]", Some(("b.png", "image/png")), &b"2"[..]),
                ("mask", Some(("m.png", "image/png")), &b"m"[..]),
            ],
            "image",
            "unsupported_value",
        ),
        (
            vec![
                ("image", Some(("a.png", "image/png")), &b"1"[..]),
                ("mask", Some(("m.png", "image/png")), &b"m"[..]),
                ("quality", None, &b"high"[..]),
            ],
            "quality",
            "unsupported_value",
        ),
        (
            vec![
                ("image", Some(("a.png", "image/png")), &b"1"[..]),
                ("n", None, &b"2"[..]),
            ],
            "n",
            "unsupported_value",
        ),
        (
            vec![("image", None, &b"not a file"[..])],
            "image",
            "invalid_type",
        ),
        (
            vec![("mask", Some(("m.png", "image/png")), &b"m"[..])],
            "image",
            "missing_required_parameter",
        ),
        (
            vec![
                ("image", Some(("a.png", "image/png")), &b"1"[..]),
                ("markup", Some(("k.png", "image/png")), &b"k"[..]),
            ],
            "markup",
            "unsupported_parameter",
        ),
    ] {
        let mut all = vec![
            ("model", None, IMAGE_MODEL.as_bytes()),
            ("prompt", None, &b"p"[..]),
        ];
        all.extend(parts);
        let (headers, body) = multipart(&all);
        let reply = send(&fake, Method::POST, EDITS, &headers, &body).await;
        assert_400(&reply, param, code);
    }
    // A JSON body is refused: edits upload files.
    let reply = send(
        &fake,
        Method::POST,
        EDITS,
        &json_headers(),
        &json_body(json!({"model": IMAGE_MODEL, "prompt": "p"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["error"]["code"], "invalid_json");
}

#[test]
fn preset_voices_become_their_profile_and_references_are_personal_voices() {
    let preset = |name: &str| decode_voice(&json!(name)).unwrap();
    assert_eq!(
        preset("alloy"),
        VoiceSpec {
            gender: Some(VoiceGender::Neutral),
            style: Some(VoiceStyle::Even),
            ..VoiceSpec::default()
        }
    );
    // `onyx` shares `mature` with `cedar`; its other style selects it back.
    assert_eq!(preset("onyx").style, Some(VoiceStyle::Firm));
    // Same profile: these select `verse` and `nova`.
    assert_eq!(preset("ash"), preset("verse"));
    assert_eq!(preset("coral").style, Some(VoiceStyle::Friendly));
    let reference = format!("vref_{}", "0".repeat(32));
    let personal = VoiceSpec {
        voice_ref: Some(reference.clone()),
        ..VoiceSpec::default()
    };
    assert_eq!(decode_voice(&json!(reference)).unwrap(), personal);
    assert_eq!(decode_voice(&json!({"id": reference})).unwrap(), personal);
    for (value, param) in [
        (json!("aria"), "voice"),
        (json!("vref_abc"), "voice"),
        (json!({"id": "voice_123"}), "voice.id"),
        (json!({"id": "x", "name": "y"}), "voice.name"),
        (json!(3), "voice"),
    ] {
        let error = decode_voice(&value).unwrap_err();
        assert_eq!(error.param.as_deref(), Some(param), "{value}");
    }
}

#[tokio::test]
async fn speech_returns_the_audio_bytes() {
    let fake = FakeAicc::default();
    fake.add_output("https://cdn.example/speech.mp3", "audio/mpeg", b"ID3audio");
    fake.respond(
        ai_methods::AUDIO_TTS,
        json!({"task_id": "tts-1", "status": "succeeded",
            "audio": {"kind": "url", "url": "https://cdn.example/speech.mp3"}}),
    );
    let reply = send(
        &fake,
        Method::POST,
        SPEECH,
        &json_headers(),
        &json_body(json!({
            "model": "gpt-4o-mini-tts@openai-main", "input": "Hello", "voice": "nova",
            "instructions": "Cheerful", "speed": 1.25, "stream_format": "audio"
        })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(
        body_bytes(reply).await,
        ("audio/mpeg".to_string(), b"ID3audio".to_vec())
    );
    let (request, _) = fake
        .requests::<AudioTextToSpeechRequest>(ai_methods::AUDIO_TTS)
        .remove(0);
    assert_eq!(request.text, "Hello");
    assert_eq!(request.voice.gender, Some(VoiceGender::Female));
    assert_eq!(request.voice.style, Some(VoiceStyle::Upbeat));
    assert_eq!(request.voice.instructions.as_deref(), Some("Cheerful"));
    assert_eq!(request.speed, Some(1.25));
    // OpenAI's default format.
    assert_eq!(
        request.output.unwrap().media_type.as_deref(),
        Some("audio/mpeg")
    );

    // AICC refuses a personal voice the caller cannot use (an API key has
    // none today): that is the voice's fault, not the model's.
    let mut refused = AiccError::new(
        AiccErrorCode::ResourceNotPermitted,
        "voice_ref does not exist or you do not have access to it",
    );
    refused.details = Some(json!({"reason": crate::service::VOICE_REF_UNAVAILABLE_REASON}));
    fake.fail_next(refused.to_krpc_error());
    let reply = send(
        &fake,
        Method::POST,
        SPEECH,
        &json_headers(),
        &json_body(json!({"model": "tts-1@openai-main", "input": "Hi", "voice": {"id": format!("vref_{}", "0".repeat(32))}})),
    )
    .await;
    assert_400(&reply, "voice", "voice_unavailable");

    let base = || json!({"model": "tts-1@openai-main", "input": "Hi", "voice": "alloy"});
    for (key, value, param, code) in [
        (
            "response_format",
            json!("ogg"),
            "response_format",
            "invalid_value",
        ),
        ("speed", json!(5), "speed", "invalid_value"),
        (
            "stream_format",
            json!("sse"),
            "stream_format",
            "unsupported_value",
        ),
        ("voice", Value::Null, "voice", "missing_required_parameter"),
    ] {
        let mut body = base();
        body[key] = value;
        let reply = send(
            &fake,
            Method::POST,
            SPEECH,
            &json_headers(),
            &json_body(body),
        )
        .await;
        assert_400(&reply, param, code);
    }
}

fn transcription(
    format: Option<&str>,
    extra: &[(&'static str, &'static [u8])],
) -> (http::HeaderMap, Vec<u8>) {
    let mut parts = vec![
        ("model", None, &b"whisper-1@openai-main"[..]),
        ("file", Some(("talk.mp3", "audio/mpeg")), &b"ID3"[..]),
    ];
    if let Some(format) = format {
        parts.push(("response_format", None, format.as_bytes()));
    }
    for (name, value) in extra {
        parts.push((name, None, value));
    }
    multipart(&parts)
}

fn asr_result(fake: &FakeAicc) {
    fake.respond(
        ai_methods::AUDIO_ASR,
        json!({
            "task_id": "asr-1", "status": "succeeded", "text": "Hello there. Bye.",
            "segments": [
                {"id": "0", "start_seconds": 0.0, "end_seconds": 1.5, "text": "Hello there.", "speaker": "A"},
                {"id": "1", "start_seconds": 1.5, "end_seconds": 62.25, "text": " Bye.", "speaker": "B"}
            ],
            "diagnostic": {"language": "english", "duration": 62.3},
            "usage": {"audio_seconds": 62.3}
        }),
    );
}

#[tokio::test]
async fn transcriptions_render_every_response_format() {
    let fake = FakeAicc::default();
    asr_result(&fake);
    let (headers, body) = transcription(None, &[("language", b"en")]);
    let reply = send(&fake, Method::POST, TRANSCRIPTIONS, &headers, &body).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(
        reply.json(),
        &json!({"text": "Hello there. Bye.", "usage": {"type": "duration", "seconds": 62.3}})
    );
    let (request, _) = fake
        .requests::<AudioSpeechRecognitionRequest>(ai_methods::AUDIO_ASR)
        .remove(0);
    assert_eq!(
        request.audio,
        ResourceRef::base64("audio/mpeg".into(), STANDARD.encode("ID3"))
    );
    assert_eq!(request.language.as_deref(), Some("en"));
    assert_eq!(request.timestamps, None);
    assert_eq!(request.diarization, None);

    let (headers, body) = transcription(Some("text"), &[]);
    let reply = send(&fake, Method::POST, TRANSCRIPTIONS, &headers, &body).await;
    assert_eq!(
        body_bytes(reply).await,
        (
            "text/plain; charset=utf-8".to_string(),
            b"Hello there. Bye.".to_vec()
        )
    );

    let (headers, body) = transcription(
        Some("verbose_json"),
        &[("timestamp_granularities[]", b"segment")],
    );
    let reply = send(&fake, Method::POST, TRANSCRIPTIONS, &headers, &body).await;
    assert_eq!(reply.json()["language"], "english");
    assert_eq!(reply.json()["duration"], 62.3);
    assert_eq!(
        reply.json()["segments"][1],
        json!({"id": 1, "start": 1.5, "end": 62.25, "text": " Bye."})
    );
    let requests = fake.requests::<AudioSpeechRecognitionRequest>(ai_methods::AUDIO_ASR);
    assert_eq!(
        requests.last().unwrap().0.timestamps.as_deref(),
        Some("segment")
    );

    let (headers, body) = transcription(Some("srt"), &[]);
    let reply = send(&fake, Method::POST, TRANSCRIPTIONS, &headers, &body).await;
    assert_eq!(
        String::from_utf8(body_bytes(reply).await.1).unwrap(),
        "1\n00:00:00,000 --> 00:00:01,500\nHello there.\n\n2\n00:00:01,500 --> 00:01:02,250\nBye.\n\n"
    );
    let (headers, body) = transcription(Some("vtt"), &[]);
    let (content_type, bytes) =
        body_bytes(send(&fake, Method::POST, TRANSCRIPTIONS, &headers, &body).await).await;
    assert_eq!(content_type, "text/vtt; charset=utf-8");
    assert!(String::from_utf8(bytes)
        .unwrap()
        .starts_with("WEBVTT\n\n00:00:00.000 --> 00:00:01.500\nHello there.\n"));

    let (headers, body) = transcription(Some("diarized_json"), &[("chunking_strategy", b"auto")]);
    let reply = send(&fake, Method::POST, TRANSCRIPTIONS, &headers, &body).await;
    assert_eq!(reply.json()["segments"][0]["speaker"], "A");
    assert_eq!(
        reply.json()["segments"][0]["type"],
        "transcript.text.segment"
    );
    let requests = fake.requests::<AudioSpeechRecognitionRequest>(ai_methods::AUDIO_ASR);
    assert_eq!(requests.last().unwrap().0.diarization, Some(true));
}

#[tokio::test]
async fn transcriptions_refuse_what_aicc_does_not_map() {
    let fake = FakeAicc::default();
    for (format, extra, param, code) in [
        (
            None,
            vec![("prompt", &b"names"[..])],
            "prompt",
            "unsupported_parameter",
        ),
        (
            None,
            vec![("temperature", &b"0.4"[..])],
            "temperature",
            "unsupported_value",
        ),
        (
            None,
            vec![("stream", &b"true"[..])],
            "stream",
            "stream_not_supported",
        ),
        (
            Some("verbose_json"),
            vec![("timestamp_granularities[]", &b"word"[..])],
            "timestamp_granularities",
            "unsupported_value",
        ),
        (
            None,
            vec![("timestamp_granularities[]", &b"segment"[..])],
            "timestamp_granularities",
            "unsupported_value",
        ),
        (Some("csv"), vec![], "response_format", "invalid_value"),
        (
            None,
            vec![("include[]", &b"logprobs"[..])],
            "include",
            "unsupported_parameter",
        ),
    ] {
        let extra = extra.into_iter().collect::<Vec<_>>();
        let (headers, body) = transcription(format, &extra);
        let reply = send(&fake, Method::POST, TRANSCRIPTIONS, &headers, &body).await;
        assert_400(&reply, param, code);
    }
    let (headers, body) = multipart(&[("model", None, b"whisper-1@openai-main")]);
    let reply = send(&fake, Method::POST, TRANSCRIPTIONS, &headers, &body).await;
    assert_400(&reply, "file", "missing_required_parameter");
    assert_eq!(fake.call_count(), 0);

    // Timestamps are needed and the model gave none.
    fake.respond(
        ai_methods::AUDIO_ASR,
        json!({"task_id": "asr-2", "status": "succeeded", "text": "Hello"}),
    );
    let (headers, body) = transcription(Some("srt"), &[]);
    let reply = send(&fake, Method::POST, TRANSCRIPTIONS, &headers, &body).await;
    assert_eq!(reply.status, StatusCode::BAD_GATEWAY);
    assert_eq!(reply.json()["error"]["code"], "unsupported_output");
}
