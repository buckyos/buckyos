//! `llama-server-tts`: speech as llama.cpp's `llama-server` serves Qwen3-TTS
//! (b12774, local-model-phase2-todo §3.6 W0-1). It keeps no voices: every
//! request carries the speaker's reference recording and its transcript.
//!
//! - `POST {base}/audio/speech` takes `input`, `lang` as a code (`en`, `ja`,
//!   ...), `speaker_ref_b64` (WAV, MP3 or FLAC), `speaker_ref_text`, `seed`
//!   and `response_format` (`wav` or `pcm`), and answers 24 kHz mono audio.
//! - There is no speed, no style and no server-side voice name.
//!
//! AICC keeps the recording of a personal voice whose model speaks through
//! this client (`service::voice`), and puts it into the resolved parameters
//! right before the call.

use super::openai_responses::{
    audio_format, decode_audio_speech, endpoint, finish_request, openai_http_error,
    provider_model_id, require_parameter_subset,
};
use super::{
    AdapterDescriptor, AdapterStatus, CodecCall, CodecRegistration, ExecutionMode, HttpBody,
    HttpRequest, HttpResponse, OperationCodec, OperationDescriptor, ProtocolError,
    ProtocolErrorKind, ProtocolExecution, ProtocolResultValue, OPENAI_AUDIO_SPEECH_OPERATION_ID,
    OPENAI_PROTOCOL_FAMILY_ID,
};
use async_trait::async_trait;
use buckyos_api::{AiccCall, ApiType, AudioTextToSpeechRequest};
use reqwest::Method;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(crate) const LLAMA_SERVER_TTS_ADAPTER_ID: &str = "llama-server-tts";
const OPENAI_AUDIO_ADAPTER_ID: &str = "openai-audio";
/// The resolved parameters that carry a personal voice to this client.
pub(crate) const SPEAKER_REF_B64: &str = "speaker_ref_b64";
pub(crate) const SPEAKER_REF_TEXT: &str = "speaker_ref_text";

pub(crate) fn llama_server_tts_adapter() -> (AdapterDescriptor, CodecRegistration) {
    let (operations, _) = super::openai_responses::openai_platform_registration();
    let speech = operations
        .get(OPENAI_AUDIO_SPEECH_OPERATION_ID)
        .expect("OpenAI speech operation must exist")
        .clone();
    (
        AdapterDescriptor {
            protocol_family_id: OPENAI_PROTOCOL_FAMILY_ID.to_owned(),
            protocol_adapter_id: LLAMA_SERVER_TTS_ADAPTER_ID.to_owned(),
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
            operation_codecs: vec![Arc::new(LlamaServerSpeechCodec { descriptor: speech })],
            native_task_codecs: Vec::new(),
        },
    )
}

struct LlamaServerSpeechCodec {
    descriptor: OperationDescriptor,
}

#[async_trait]
impl OperationCodec for LlamaServerSpeechCodec {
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
            return Err(openai_http_error(
                response.status,
                &response.body,
                &response.request_id,
                response.retry_after,
            ));
        }
        decode_audio_speech(response)
    }
}

fn unsupported(message: &str) -> ProtocolError {
    ProtocolError::new(ProtocolErrorKind::UnsupportedOperation, message)
}

fn encode_speech(
    request: &AudioTextToSpeechRequest,
    call: &CodecCall<'_>,
) -> ProtocolResultValue<HttpRequest> {
    let parameters = &call.input.resolved_parameters;
    require_parameter_subset(
        parameters,
        &[SPEAKER_REF_B64, SPEAKER_REF_TEXT, "language"],
        "speech",
    )?;
    let reference = parameters
        .get(SPEAKER_REF_B64)
        .and_then(Value::as_str)
        .filter(|audio| !audio.is_empty())
        .ok_or_else(|| unsupported("llama-server speech needs a personal voice's recording"))?;
    let mut body = Map::from_iter([
        ("model".to_owned(), json!(provider_model_id(call)?)),
        ("input".to_owned(), json!(request.text)),
        (SPEAKER_REF_B64.to_owned(), json!(reference)),
    ]);
    if let Some(transcript) = parameters.get(SPEAKER_REF_TEXT) {
        let transcript = transcript.as_str().ok_or_else(|| {
            ProtocolError::invalid_request("resolved speaker_ref_text must be a string")
        })?;
        if !transcript.is_empty() {
            body.insert(SPEAKER_REF_TEXT.to_owned(), json!(transcript));
        }
    }
    if let Some(language) = parameters.get("language") {
        let name = language.as_str().ok_or_else(|| {
            ProtocolError::invalid_request("resolved speech language must be a string")
        })?;
        let code = crate::canonical::qwen_tts_language_code(name)
            .ok_or_else(|| unsupported("llama-server speech does not speak this language"))?;
        body.insert("lang".to_owned(), json!(code));
    }
    if request.speed.is_some_and(|speed| speed != 1.0) {
        return Err(unsupported("llama-server speech has no speed setting"));
    }
    let format = match request.output.as_ref() {
        Some(output) if output.sample_rate.is_some() => {
            return Err(unsupported("llama-server speech is always 24 kHz"));
        }
        Some(output) => match output.media_type.as_deref() {
            None => "wav",
            Some(media_type) => match audio_format(media_type)? {
                format @ ("wav" | "pcm") => format,
                _ => return Err(unsupported("llama-server speech answers WAV or PCM only")),
            },
        },
        None => "wav",
    };
    body.insert("response_format".to_owned(), json!(format));
    call.context.validate()?;
    let mut http = HttpRequest::new(
        Method::POST,
        endpoint(&call.context.base_url, "audio/speech")?,
    );
    http.body = HttpBody::Json(Value::Object(body));
    finish_request(&mut http, call.context)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{CodecContext, CodecInput, CodecLimits, ResolvedCredential};
    use buckyos_api::{AiOutputOptions, ProviderStateCoordinate, VoiceSpec};
    use bytes::Bytes;
    use reqwest::header::{HeaderMap, HeaderValue, CONTENT_TYPE};
    use reqwest::StatusCode;
    use std::time::Duration;

    fn context() -> CodecContext {
        CodecContext {
            base_url: "http://127.0.0.1:3180/kapi/local-models/v1".into(),
            state_coordinate: ProviderStateCoordinate {
                provider_profile_id: "buckyos-local".into(),
                adapter_type: LLAMA_SERVER_TTS_ADAPTER_ID.into(),
                origin_provider: "qwen".into(),
                origin_model: "qwen3-tts-12hz-0.6b-base".into(),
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

    fn speech(output: Option<AiOutputOptions>) -> AudioTextToSpeechRequest {
        let mut request = AudioTextToSpeechRequest::new(
            "qwen3-tts-12hz-0.6b-base@local",
            "ろうそくを吹き消すと、みんなが拍手しました。".to_owned(),
            VoiceSpec {
                voice_ref: Some("vref_0123456789abcdef0123456789abcdef".into()),
                language: Some("ja-JP".into()),
                ..VoiceSpec::default()
            },
        );
        request.output = output;
        request
    }

    fn encode(
        request: AudioTextToSpeechRequest,
        parameters: &[(&str, Value)],
    ) -> ProtocolResultValue<HttpRequest> {
        let (_, registration) = llama_server_tts_adapter();
        let input = CodecInput {
            canonical_request: AiccCall::AudioTextToSpeech(request),
            resolved_parameters: parameters
                .iter()
                .map(|(name, value)| ((*name).to_owned(), value.clone()))
                .chain([("provider_model_id".to_owned(), json!("qwen3-tts-12hz-0.6b-base"))])
                .collect(),
        };
        let context = context();
        registration.operation_codecs[0].encode(&CodecCall {
            api_type: ApiType::AudioTextToSpeech,
            input: &input,
            context: &context,
        })
    }

    #[test]
    fn speech_carries_the_recording_the_transcript_and_the_language_code() {
        let voice = [
            (SPEAKER_REF_B64, json!("UklGRiQAAABXQVZF")),
            (SPEAKER_REF_TEXT, json!("Good morning.")),
            ("language", json!("Japanese")),
        ];
        let request = encode(speech(None), &voice).unwrap();
        assert_eq!(request.url, "http://127.0.0.1:3180/kapi/local-models/v1/audio/speech");
        let HttpBody::Json(body) = request.body else {
            panic!("expected a JSON body")
        };
        assert_eq!(
            body,
            json!({
                "model": "qwen3-tts-12hz-0.6b-base",
                "input": "ろうそくを吹き消すと、みんなが拍手しました。",
                "speaker_ref_b64": "UklGRiQAAABXQVZF",
                "speaker_ref_text": "Good morning.",
                "lang": "ja",
                "response_format": "wav",
            })
        );
        assert_eq!(request.headers.get("authorization").unwrap(), "Bearer local-key");

        let pcm = speech(Some(AiOutputOptions { media_type: Some("audio/pcm".into()), ..Default::default() }));
        let HttpBody::Json(body) = encode(pcm, &voice).unwrap().body else {
            panic!("expected a JSON body")
        };
        assert_eq!(body["response_format"], "pcm");
    }

    #[test]
    fn what_llama_server_cannot_do_is_refused_before_the_call() {
        let voice = [(SPEAKER_REF_B64, json!("UklGRg=="))];
        let mp3 = speech(Some(AiOutputOptions { media_type: Some("audio/mpeg".into()), ..Default::default() }));
        assert_eq!(encode(mp3, &voice).unwrap_err().kind, ProtocolErrorKind::UnsupportedOperation);
        let mut fast = speech(None);
        fast.speed = Some(1.5);
        assert_eq!(encode(fast, &voice).unwrap_err().kind, ProtocolErrorKind::UnsupportedOperation);
        let rate = speech(Some(AiOutputOptions { sample_rate: Some(16_000), ..Default::default() }));
        assert_eq!(encode(rate, &voice).unwrap_err().kind, ProtocolErrorKind::UnsupportedOperation);
        assert_eq!(
            encode(speech(None), &[]).unwrap_err().kind,
            ProtocolErrorKind::UnsupportedOperation,
            "no recording: a server voice name means nothing here"
        );
        assert!(encode(speech(None), &[(SPEAKER_REF_B64, json!("UklGRg==")), ("voice", json!("aicc_x"))]).is_err());
        assert!(encode(speech(None), &[(SPEAKER_REF_B64, json!("UklGRg==")), ("language", json!("Klingon"))]).is_err());
    }

    #[tokio::test]
    async fn the_answer_is_wav_audio() {
        let (_, registration) = llama_server_tts_adapter();
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("audio/wav"));
        let ProtocolExecution::Immediate(output) = registration.operation_codecs[0]
            .decode(HttpResponse {
                status: StatusCode::OK,
                headers,
                body: Bytes::from_static(b"RIFF\x24\0\0\0WAVEfmt "),
                request_id: "req".into(),
                retry_after: None,
            })
            .await
            .unwrap()
        else {
            panic!("expected immediate audio")
        };
        assert_eq!(output.artifacts.len(), 1);
        let error = registration.operation_codecs[0]
            .decode(HttpResponse {
                status: StatusCode::UNAUTHORIZED,
                headers: HeaderMap::new(),
                body: Bytes::from_static(br#"{"error":{"code":401,"message":"Invalid API Key","type":"authentication_error"}}"#),
                request_id: "req".into(),
                retry_after: None,
            })
            .await
            .unwrap_err();
        assert_eq!(error.http_status, Some(401));
    }
}
