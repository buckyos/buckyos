//! `legacy-openai-audio`: OpenAI-style speech as self-hosted speech servers
//! implement it, rather than as OpenAI documents it.
//!
//! The reference is vLLM-Omni's speech API
//! (<https://docs.vllm.ai/projects/vllm-omni/en/stable/serving/speech_api/>),
//! which `src/tools/qwen3_tts_server` also follows. Against `openai-audio` it
//! differs in three ways:
//!
//! - `POST {base}/audio/speech` takes a `language` name (`English`,
//!   `Japanese`, ...) and `voice` may name a voice uploaded to the server.
//! - `POST {base}/audio/voices` uploads a voice as multipart `audio_sample`,
//!   `name`, `consent` and an optional `ref_text` transcript, and answers
//!   `{"success": true, "voice": {...}}`. OpenAI's own custom voices need a
//!   recorded consent object and take no transcript.
//! - `DELETE {base}/audio/voices/{name}` removes it again; a name the server
//!   does not know answers 404.
//!
//! Voice upload and removal are not inference operations: AICC's personal
//! voice service (`service::voice`) calls them directly.

use super::openai_responses::{
    audio_format, decode_audio_speech, default_audio_input_file_name, endpoint, finish_request,
    openai_http_error, provider_model_id, require_parameter_subset,
};
use super::{
    AdapterDescriptor, AdapterStatus, CodecCall, CodecContext, CodecRegistration, ExecutionMode,
    HttpBody, HttpRequest, HttpResponse, MultipartBody, MultipartPart, OperationCodec,
    OperationDescriptor, ProtocolError, ProtocolErrorKind, ProtocolExecution, ProtocolResultValue,
    OPENAI_AUDIO_SPEECH_OPERATION_ID, OPENAI_PROTOCOL_FAMILY_ID,
};
use async_trait::async_trait;
use buckyos_api::{AiccCall, ApiType, AudioTextToSpeechRequest};
use reqwest::{Method, StatusCode};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(crate) const LEGACY_OPENAI_AUDIO_ADAPTER_ID: &str = "legacy-openai-audio";
const OPENAI_AUDIO_ADAPTER_ID: &str = "openai-audio";

pub(crate) fn legacy_openai_audio_adapter() -> (AdapterDescriptor, CodecRegistration) {
    let (operations, _) = super::openai_responses::openai_platform_registration();
    let speech = operations
        .get(OPENAI_AUDIO_SPEECH_OPERATION_ID)
        .expect("OpenAI speech operation must exist")
        .clone();
    (
        AdapterDescriptor {
            protocol_family_id: OPENAI_PROTOCOL_FAMILY_ID.to_owned(),
            protocol_adapter_id: LEGACY_OPENAI_AUDIO_ADAPTER_ID.to_owned(),
            interface_generation: "v1".to_owned(),
            base_adapter_id: Some(OPENAI_AUDIO_ADAPTER_ID.to_owned()),
            status: AdapterStatus::Stable,
            custom_provider_selectable: false,
            default_base_url: super::DEFAULT_CLIENT_BASE_URL.to_owned(),
            probe: None,
            credential: super::AdapterCredentialContract::bearer(),
            operations: BTreeMap::from([(speech.operation_id.clone(), speech.clone())]),
        },
        CodecRegistration {
            operation_codecs: vec![Arc::new(EcosystemSpeechCodec { descriptor: speech })],
            native_task_codecs: Vec::new(),
        },
    )
}

struct EcosystemSpeechCodec {
    descriptor: OperationDescriptor,
}

#[async_trait]
impl OperationCodec for EcosystemSpeechCodec {
    fn descriptor(&self) -> &OperationDescriptor {
        &self.descriptor
    }

    fn api_type(&self) -> ApiType {
        ApiType::AudioTextToSpeech
    }

    fn execution_modes(&self) -> BTreeSet<ExecutionMode> {
        BTreeSet::from([ExecutionMode::Immediate])
    }

    fn encode(&self, call: &CodecCall<'_>) -> ProtocolResultValue<HttpRequest> {
        let AiccCall::AudioTextToSpeech(request) = &call.input.canonical_request else {
            return Err(ProtocolError::invalid_request(
                "speech codec received the wrong canonical request",
            ));
        };
        encode_speech(request, call)
    }

    async fn decode(&self, response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
        if !response.status.is_success() {
            return Err(server_error(&response));
        }
        decode_audio_speech(response)
    }
}

fn encode_speech(
    request: &AudioTextToSpeechRequest,
    call: &CodecCall<'_>,
) -> ProtocolResultValue<HttpRequest> {
    require_parameter_subset(
        &call.input.resolved_parameters,
        &["voice", "language"],
        "speech",
    )?;
    let voice = call
        .input
        .resolved_parameters
        .get("voice")
        .and_then(Value::as_str)
        .filter(|voice| !voice.is_empty())
        .ok_or_else(|| {
            ProtocolError::new(
                ProtocolErrorKind::UnsupportedOperation,
                "speech requires a resolved server voice",
            )
        })?;
    let mut body = Map::from_iter([
        ("model".to_owned(), json!(provider_model_id(call)?)),
        ("input".to_owned(), json!(request.text)),
        ("voice".to_owned(), json!(voice)),
    ]);
    if let Some(language) = call.input.resolved_parameters.get("language") {
        if !language.is_string() {
            return Err(ProtocolError::invalid_request(
                "resolved speech language must be a string",
            ));
        }
        body.insert("language".to_owned(), language.clone());
    }
    if let Some(speed) = request.speed {
        body.insert("speed".to_owned(), json!(speed));
    }
    if let Some(output) = &request.output {
        if output.sample_rate.is_some() {
            return Err(ProtocolError::new(
                ProtocolErrorKind::UnsupportedOperation,
                "speech does not accept an arbitrary sample rate",
            ));
        }
        if let Some(media_type) = &output.media_type {
            body.insert(
                "response_format".to_owned(),
                json!(audio_format(media_type)?),
            );
        }
    }
    call.context.validate()?;
    let mut http = HttpRequest::new(
        Method::POST,
        endpoint(&call.context.base_url, "audio/speech")?,
    );
    http.body = HttpBody::Json(Value::Object(body));
    finish_request(&mut http, call.context)
}

/// What `audio.voice.create` uploads. The recording and its transcript go to
/// the device and nowhere else.
pub(crate) struct VoiceUpload {
    /// The name the server stores the voice under.
    pub name: String,
    /// Recorded with the voice; AICC passes the reference it issues.
    pub consent: String,
    pub reference_text: String,
    pub audio: bytes::Bytes,
    pub mime: String,
}

impl std::fmt::Debug for VoiceUpload {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VoiceUpload")
            .field("name", &self.name)
            .field("audio_bytes", &self.audio.len())
            .field("mime", &self.mime)
            .finish_non_exhaustive()
    }
}

pub(crate) fn encode_voice_create(
    context: &CodecContext,
    upload: VoiceUpload,
) -> ProtocolResultValue<HttpRequest> {
    context.validate()?;
    let mime = upload
        .mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_owned();
    let file_name = default_audio_input_file_name(&mime).replace("audio-input", "voice-sample");
    let mut body = MultipartBody::new(8, context.limits.max_request_bytes)?;
    body.push(MultipartPart::file(
        "audio_sample",
        upload.audio,
        file_name,
        mime,
    ))?;
    body.push(MultipartPart::bytes("name", upload.name))?;
    body.push(MultipartPart::bytes("consent", upload.consent))?;
    body.push(MultipartPart::bytes("ref_text", upload.reference_text))?;
    let mut request = HttpRequest::new(Method::POST, endpoint(&context.base_url, "audio/voices")?);
    request.body = HttpBody::Multipart(body);
    finish_request(&mut request, context)
}

/// The server stored the voice under `name`.
pub(crate) fn decode_voice_create(response: &HttpResponse, name: &str) -> ProtocolResultValue<()> {
    if !response.status.is_success() {
        return Err(server_error(response));
    }
    let value: Value = serde_json::from_slice(&response.body)
        .map_err(|_| ProtocolError::invalid_response("voice upload response is not JSON"))?;
    let stored = value.get("success").and_then(Value::as_bool) == Some(true)
        && value.pointer("/voice/name").and_then(Value::as_str) == Some(name);
    if !stored {
        return Err(ProtocolError::invalid_response(
            "voice upload response does not confirm the voice",
        ));
    }
    Ok(())
}

pub(crate) fn encode_voice_delete(
    context: &CodecContext,
    name: &str,
) -> ProtocolResultValue<HttpRequest> {
    context.validate()?;
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err(ProtocolError::invalid_request(
            "server voice name is invalid",
        ));
    }
    let mut request = HttpRequest::new(
        Method::DELETE,
        endpoint(&context.base_url, &format!("audio/voices/{name}"))?,
    );
    request.body = HttpBody::Empty;
    finish_request(&mut request, context)
}

/// `true` when the server removed the voice, `false` when it never had it.
pub(crate) fn decode_voice_delete(response: &HttpResponse) -> ProtocolResultValue<bool> {
    match response.status {
        status if status.is_success() => Ok(true),
        StatusCode::NOT_FOUND => Ok(false),
        _ => Err(server_error(response)),
    }
}

/// vLLM-Omni answers voice errors as `{"success": false, "error": "..."}`
/// and speech errors in the OpenAI shape.
fn server_error(response: &HttpResponse) -> ProtocolError {
    let value: Option<Value> = serde_json::from_slice(&response.body).ok();
    match value
        .as_ref()
        .and_then(|value| value.get("error"))
        .and_then(Value::as_str)
    {
        Some(message) => {
            let body = json!({"error": {"message": message}}).to_string();
            openai_http_error(
                response.status,
                body.as_bytes(),
                &response.request_id,
                response.retry_after,
            )
        }
        None => openai_http_error(
            response.status,
            &response.body,
            &response.request_id,
            response.retry_after,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{CodecInput, CodecLimits, ResolvedCredential};
    use buckyos_api::{AiOutputOptions, ProviderStateCoordinate, VoiceSpec};
    use reqwest::header::HeaderMap;
    use std::time::Duration;

    fn context() -> CodecContext {
        CodecContext {
            base_url: "http://127.0.0.1:8091/v1".into(),
            state_coordinate: ProviderStateCoordinate {
                provider_profile_id: "vllm-omni".into(),
                adapter_type: LEGACY_OPENAI_AUDIO_ADAPTER_ID.into(),
                origin_provider: "qwen".into(),
                origin_model: "qwen3-tts-12hz-1.7b-base".into(),
            },
            state_namespace: None,
            credential: Some(ResolvedCredential::bearer("secret://local", "local-key").unwrap()),
            resources: BTreeMap::new(),
            limits: CodecLimits {
                request_timeout: Duration::from_secs(30),
                max_request_bytes: 32 * 1024 * 1024,
                max_response_bytes: 64 * 1024 * 1024,
            },
        }
    }

    fn response(status: u16, body: Value) -> HttpResponse {
        HttpResponse {
            status: StatusCode::from_u16(status).unwrap(),
            headers: HeaderMap::new(),
            body: body.to_string().into(),
            request_id: "req".into(),
            retry_after: None,
        }
    }

    #[test]
    fn speech_names_the_server_voice_and_language() {
        let (_, registration) = legacy_openai_audio_adapter();
        let codec = &registration.operation_codecs[0];
        let mut request = AudioTextToSpeechRequest::new(
            "Qwen/Qwen3-TTS-12Hz-1.7B-Base@local",
            "ろうそくを吹き消すと、みんなが拍手しました。".to_owned(),
            VoiceSpec {
                voice_ref: Some("vref_0123456789abcdef0123456789abcdef".into()),
                language: Some("ja-JP".into()),
                ..VoiceSpec::default()
            },
        );
        request.output = Some(AiOutputOptions {
            media_type: Some("audio/wav".into()),
            ..AiOutputOptions::default()
        });
        let input = CodecInput {
            canonical_request: AiccCall::AudioTextToSpeech(request),
            resolved_parameters: BTreeMap::from([
                (
                    "provider_model_id".into(),
                    json!("Qwen/Qwen3-TTS-12Hz-1.7B-Base"),
                ),
                ("voice".into(), json!("aicc_0123")),
                ("language".into(), json!("Japanese")),
            ]),
        };
        let context = context();
        let http = codec
            .encode(&CodecCall {
                api_type: ApiType::AudioTextToSpeech,
                input: &input,
                context: &context,
            })
            .unwrap();
        assert_eq!(http.url, "http://127.0.0.1:8091/v1/audio/speech");
        let HttpBody::Json(body) = &http.body else {
            panic!("speech is JSON");
        };
        assert_eq!(
            body,
            &json!({
                "model": "Qwen/Qwen3-TTS-12Hz-1.7B-Base",
                "input": "ろうそくを吹き消すと、みんなが拍手しました。",
                "voice": "aicc_0123",
                "language": "Japanese",
                "response_format": "wav"
            })
        );
        assert_eq!(
            http.headers.get("authorization").unwrap().to_str().unwrap(),
            "Bearer local-key"
        );

        // Without a resolved voice the codec refuses instead of picking one.
        let mut bare = input.clone();
        bare.resolved_parameters.remove("voice");
        assert!(codec
            .encode(&CodecCall {
                api_type: ApiType::AudioTextToSpeech,
                input: &bare,
                context: &context,
            })
            .is_err());
    }

    #[test]
    fn voices_are_uploaded_with_their_transcript_and_deleted_by_name() {
        let context = context();
        let upload = encode_voice_create(
            &context,
            VoiceUpload {
                name: "aicc_0123".into(),
                consent: "vref_0123456789abcdef0123456789abcdef".into(),
                reference_text: "I recorded this at home.".into(),
                audio: bytes::Bytes::from_static(b"RIFF....WAVE"),
                mime: "audio/wav".into(),
            },
        )
        .unwrap();
        assert_eq!(upload.method, Method::POST);
        assert_eq!(upload.url, "http://127.0.0.1:8091/v1/audio/voices");
        let HttpBody::Multipart(body) = &upload.body else {
            panic!("voice upload is multipart");
        };
        let names = body
            .parts()
            .iter()
            .map(|part| part.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["audio_sample", "name", "consent", "ref_text"]);

        assert!(decode_voice_create(
            &response(
                200,
                json!({"success": true, "voice": {"name": "aicc_0123"}})
            ),
            "aicc_0123"
        )
        .is_ok());
        assert!(decode_voice_create(
            &response(200, json!({"success": true, "voice": {"name": "other"}})),
            "aicc_0123"
        )
        .is_err());
        let refused = decode_voice_create(
            &response(
                400,
                json!({"success": false, "error": "Voice 'aicc_0123' already exists"}),
            ),
            "aicc_0123",
        )
        .unwrap_err();
        assert!(
            refused.message.contains("already exists"),
            "{}",
            refused.message
        );

        let delete = encode_voice_delete(&context, "aicc_0123").unwrap();
        assert_eq!(delete.method, Method::DELETE);
        assert_eq!(
            delete.url,
            "http://127.0.0.1:8091/v1/audio/voices/aicc_0123"
        );
        assert!(encode_voice_delete(&context, "../models").is_err());
        assert_eq!(
            decode_voice_delete(&response(200, json!({"success": true}))).unwrap(),
            true
        );
        assert_eq!(
            decode_voice_delete(&response(
                404,
                json!({"success": false, "error": "not found"})
            ))
            .unwrap(),
            false
        );
        assert!(decode_voice_delete(&response(500, json!({}))).is_err());
    }
}
