//! `audio.caption` over Chat Completions: the audio goes in an `input_audio`
//! message part, the fixed description task in a text part, and segments come
//! back as a JSON object (`response_format` json_schema).
//!
//! AICC owns the time axis. Before encoding, [`settle_time_range`] reads the
//! source duration and turns an omitted `time_range` into the whole audio;
//! encoding cuts the range out of WAV / MP3 itself, so the model only hears
//! that range and answers in seconds from its start; decoding checks the
//! segments against the range and moves them onto the source time axis once.

use super::{
    CodecCall, CodecContext, CodecInput, ExecutionMode, HttpBody, HttpRequest, HttpResponse,
    OperationCodec, OperationDescriptor, ProtocolError, ProtocolExecution, ProtocolOutput,
    ProtocolResultValue,
};
use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use buckyos_api::{
    AiccCall, ApiType, AudioCaption, AudioCaptionRequest, AudioCaptionSegment, AudioCaptionStyle,
    TimeRange,
};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::sync::Arc;

/// A `time_range` end this far past the measured duration is read as the
/// end of the audio (decoders disagree by a frame or two).
const DURATION_SLACK_SECONDS: f64 = 0.1;

/// The task every backend is given; callers do not write prompts.
const TASK: &str = "Describe how this music sounds: its most noticeable qualities and the sounds that create them. Prefer instruments and timbres you can hear, rhythm and dynamics, and how they change. Do not give beat-level timings, an exact BPM or editing advice.";
const SHORT: &str = "Length: one or two sentences.";
const DENSE: &str = "Length: a detailed paragraph covering instrumentation, timbre, rhythm, dynamics and changes within the audio.";
const PLAIN_REPLY: &str = "Reply with the description only, without a heading or commentary.";
const JSON_REPLY: &str = "Reply with a JSON object: {\"text\": <description of the whole audio>, \"segments\": [{\"start_seconds\": <number>, \"end_seconds\": <number>, \"text\": <string>}]}.";
pub(crate) const RESPONSE_SCHEMA_NAME: &str = "audio_caption";

/// Fills in the range a request analyzes and checks it against the audio, so
/// every protocol client sees the same explicit range. Runs once the audio is
/// materialized; without its bytes (a URL handed through) nothing changes.
pub(crate) fn settle_time_range(
    input: &mut CodecInput,
    context: &CodecContext,
) -> Result<(), String> {
    let AiccCall::AudioCaption(request) = &mut input.canonical_request else {
        return Ok(());
    };
    let Ok(audio) = context.materialized_resource(&request.audio) else {
        return Ok(());
    };
    if audio.url.is_some() {
        return Ok(());
    }
    let duration = crate::media::probe(&audio.bytes)
        .ok()
        .filter(|facts| facts.has_audio)
        .and_then(|facts| facts.duration_seconds)
        .filter(|seconds| *seconds > 0.0);
    match (request.time_range.as_mut(), duration) {
        (Some(range), Some(duration)) => {
            if range.start_seconds >= duration {
                return Err(format!(
                    "time_range starts at {} s, but the audio is only {} s long",
                    range.start_seconds,
                    seconds_text(duration)
                ));
            }
            if range.end_seconds > duration + DURATION_SLACK_SECONDS {
                return Err(format!(
                    "time_range ends at {} s, past the end of the {} s audio",
                    range.end_seconds,
                    seconds_text(duration)
                ));
            }
            range.end_seconds = range.end_seconds.min(duration);
        }
        (Some(_), None) => {
            return Err(format!(
                "time_range needs WAV or MP3 audio, whose length AICC can read; this audio is {}",
                audio.mime
            ));
        }
        (None, Some(duration)) => {
            request.time_range = Some(TimeRange {
                start_seconds: 0.0,
                end_seconds: duration,
            });
        }
        (None, None) => {}
    }
    Ok(())
}

pub(crate) struct ChatAudioCaptionCodec {
    /// The Chat Completions codec: its error mapping is reused.
    pub(crate) inner: Arc<dyn OperationCodec>,
    pub(crate) descriptor: OperationDescriptor,
}

#[async_trait]
impl OperationCodec for ChatAudioCaptionCodec {
    fn descriptor(&self) -> &OperationDescriptor {
        &self.descriptor
    }

    fn api_type(&self) -> ApiType {
        ApiType::AudioCaption
    }

    fn execution_modes(&self) -> BTreeSet<ExecutionMode> {
        BTreeSet::from([ExecutionMode::Immediate])
    }

    fn encode(&self, call: &CodecCall<'_>) -> ProtocolResultValue<HttpRequest> {
        let AiccCall::AudioCaption(request) = &call.input.canonical_request else {
            return Err(ProtocolError::invalid_request(
                "Chat Completions audio captioning requires an audio.caption request",
            ));
        };
        if let Some(key) = call
            .input
            .resolved_parameters
            .keys()
            .find(|key| !matches!(key.as_str(), "provider_model_id" | "reasoning"))
        {
            return Err(ProtocolError::invalid_request(format!(
                "Chat Completions audio captioning has no provider parameter `{key}`"
            )));
        }
        let model = call
            .input
            .resolved_parameters
            .get("provider_model_id")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                ProtocolError::invalid_request(
                    "Chat Completions audio captioning requires a provider model ID",
                )
            })?;
        let source = call.context.materialized_resource(&request.audio)?;
        let (bytes, mime, seconds) = excerpt(&source.bytes, &source.mime, request)?;
        let format = input_audio_format(&mime).ok_or_else(|| {
            ProtocolError::invalid_request(format!(
                "Chat Completions audio input does not take {mime}"
            ))
        })?;
        let mut body = Map::from_iter([
            ("model".to_owned(), json!(model)),
            (
                "messages".to_owned(),
                json!([{"role": "user", "content": [
                    {"type": "input_audio", "input_audio": {"data": STANDARD.encode(&bytes), "format": format}},
                    {"type": "text", "text": prompt(request, seconds)}
                ]}]),
            ),
        ]);
        if request.candidate_count() > 1 {
            body.insert("n".to_owned(), json!(request.candidate_count()));
        }
        if request.wants_segments() {
            body.insert("response_format".to_owned(), response_format());
        }
        if let Some(reasoning) = call.input.resolved_parameters.get("reasoning") {
            if !reasoning.is_object() {
                return Err(ProtocolError::invalid_request(
                    "Chat Completions audio captioning reasoning must be an object",
                ));
            }
            body.insert("reasoning".to_owned(), reasoning.clone());
        }
        let mut wire = HttpRequest::new(
            reqwest::Method::POST,
            format!(
                "{}/chat/completions",
                call.context.base_url.trim_end_matches('/')
            ),
        );
        wire.body = HttpBody::Json(Value::Object(body));
        call.context.finalize_request(
            &mut wire,
            super::CredentialKind::Bearer,
            "Chat Completions audio captioning requires credentials",
            "Chat Completions audio captioning requires bearer credentials",
        )
    }

    async fn decode(&self, response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
        if !response.status.is_success() {
            return self.inner.decode(response).await;
        }
        Err(ProtocolError::invalid_configuration(
            "audio.caption results are decoded against their request",
        ))
    }

    async fn decode_with_input(
        &self,
        response: HttpResponse,
        input: &CodecInput,
    ) -> ProtocolResultValue<ProtocolExecution> {
        if !response.status.is_success() {
            return self.inner.decode(response).await;
        }
        let AiccCall::AudioCaption(request) = &input.canonical_request else {
            return Err(ProtocolError::invalid_configuration(
                "audio.caption codec received another request",
            ));
        };
        let request_id = response.request_id.clone();
        let body: Value = response.json(self.descriptor.max_response_bytes)?;
        let usage = super::openai_chat_completions::decode_usage(body.get("usage"))?;
        let captions = decode_captions(&body, request)
            .map_err(|error| error.with_request_id(Some(request_id)))?;
        Ok(ProtocolExecution::Immediate(ProtocolOutput {
            value: json!({ "captions": captions }),
            usage,
            artifacts: Vec::new(),
        }))
    }
}

/// The audio to send: the requested range cut out of the source when it is
/// not the whole source, and its length in seconds when known.
fn excerpt(
    source: &[u8],
    mime: &str,
    request: &AudioCaptionRequest,
) -> ProtocolResultValue<(Vec<u8>, String, Option<f64>)> {
    let facts = crate::media::probe(source).ok();
    let duration = facts.as_ref().and_then(|facts| facts.duration_seconds);
    let Some(range) = &request.time_range else {
        return Ok((source.to_vec(), mime.to_owned(), duration));
    };
    let whole = duration.is_some_and(|duration| {
        range.start_seconds <= 1e-3 && range.end_seconds >= duration - 1e-3
    });
    if whole {
        return Ok((source.to_vec(), mime.to_owned(), duration));
    }
    let excerpt = crate::media::clip_audio(source, range.start_seconds, range.end_seconds)
        .map_err(|error| {
            ProtocolError::invalid_request(format!(
                "cannot cut time_range out of this audio: {error}"
            ))
        })?;
    Ok((
        excerpt.bytes,
        excerpt.container.mime().to_owned(),
        Some(excerpt.duration_seconds),
    ))
}

pub(crate) fn input_audio_format(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/ogg" => "ogg",
        "audio/aac" => "aac",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "audio/webm" => "webm",
        _ => return None,
    })
}

/// The fixed task, with the length, language and segment lines the request
/// asks for. `seconds` is the length of the audio actually sent.
pub(crate) fn prompt(request: &AudioCaptionRequest, seconds: Option<f64>) -> String {
    let mut lines = vec![TASK.to_owned()];
    lines.push(
        match request.style.unwrap_or_default() {
            AudioCaptionStyle::Short => SHORT,
            AudioCaptionStyle::Dense => DENSE,
        }
        .to_owned(),
    );
    if let Some(language) = &request.language {
        lines.push(format!("Language: write every description in {language}."));
    }
    if request.wants_segments() {
        let length = seconds
            .map(|seconds| format!(", which is {} seconds long", seconds_text(seconds)))
            .unwrap_or_default();
        lines.push(format!(
            "Segments: split the audio at clear musical changes and describe each segment in one sentence that reads on its own. Times are in seconds from the start of this audio{length}. Segments must be in time order, contiguous, and together cover the whole audio. A single segment is fine when the music does not change."
        ));
        lines.push(JSON_REPLY.to_owned());
    } else {
        lines.push(PLAIN_REPLY.to_owned());
    }
    lines.join("\n")
}

fn response_format() -> Value {
    json!({
        "type": "json_schema",
        "json_schema": {
            "name": RESPONSE_SCHEMA_NAME,
            "strict": true,
            "schema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["text", "segments"],
                "properties": {
                    "text": {"type": "string"},
                    "segments": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "additionalProperties": false,
                            "required": ["start_seconds", "end_seconds", "text"],
                            "properties": {
                                "start_seconds": {"type": "number"},
                                "end_seconds": {"type": "number"},
                                "text": {"type": "string"}
                            }
                        }
                    }
                }
            }
        }
    })
}

/// `12`, `12.5`, `12.345`: the shortest of up to three decimals.
fn seconds_text(seconds: f64) -> String {
    let text = format!("{seconds:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn decode_captions(
    body: &Value,
    request: &AudioCaptionRequest,
) -> ProtocolResultValue<Vec<AudioCaption>> {
    let mut choices = body
        .get("choices")
        .and_then(Value::as_array)
        .ok_or_else(|| ProtocolError::invalid_response("Chat Completions response has no choices"))?
        .iter()
        .collect::<Vec<_>>();
    choices.sort_by_key(|choice| choice.get("index").and_then(Value::as_u64).unwrap_or(0));
    let wanted = request.candidate_count() as usize;
    if choices.len() < wanted {
        return Err(ProtocolError::invalid_response(format!(
            "the model returned {} of the {wanted} requested candidates",
            choices.len()
        )));
    }
    choices
        .into_iter()
        .take(wanted)
        .enumerate()
        .map(|(index, choice)| {
            let content = choice_text(choice).ok_or_else(|| {
                ProtocolError::invalid_response(format!("candidate {index} has no text"))
            })?;
            let caption = if request.wants_segments() {
                segmented_caption(&content, request.time_range.as_ref())
            } else {
                plain_caption(&content)
            };
            caption.map_err(|reason| {
                ProtocolError::invalid_response(format!("candidate {index}: {reason}"))
            })
        })
        .collect()
}

/// The assistant text of one choice; a string or text parts.
fn choice_text(choice: &Value) -> Option<String> {
    let message = choice.get("message")?;
    let text = match message.get("content")? {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter(|part| part.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(""),
        _ => return None,
    };
    (!text.trim().is_empty()).then_some(text)
}

fn plain_caption(content: &str) -> Result<AudioCaption, String> {
    let text = content.trim();
    if text.is_empty() {
        return Err("the description is empty".into());
    }
    Ok(AudioCaption {
        text: text.to_owned(),
        segments: None,
    })
}

/// Parses `{"text", "segments"}` (fenced or wrapped in prose is tolerated)
/// and places the segments on the source time axis.
pub(crate) fn segmented_caption(
    content: &str,
    range: Option<&TimeRange>,
) -> Result<AudioCaption, String> {
    let object = json_object(content).ok_or("the reply is not the requested JSON object")?;
    let text = object
        .get("text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or("the reply has no description of the whole audio")?
        .to_owned();
    let raw = object
        .get("segments")
        .and_then(Value::as_array)
        .filter(|segments| !segments.is_empty())
        .ok_or("segments were requested but the model gave none")?;
    let mut segments = Vec::with_capacity(raw.len());
    for (index, segment) in raw.iter().enumerate() {
        let bound = |key: &str| {
            segment
                .get(key)
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite())
                .ok_or_else(|| format!("segment {index} has no numeric {key}"))
        };
        let text = segment
            .get("text")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| format!("segment {index} has no description"))?;
        segments.push(AudioCaptionSegment {
            start_seconds: bound("start_seconds")?,
            end_seconds: bound("end_seconds")?,
            text: text.to_owned(),
        });
    }
    let (offset, length) = match range {
        Some(range) => (range.start_seconds, Some(range.end_seconds - range.start_seconds)),
        None => (0.0, None),
    };
    place_segments(&mut segments, length)?;
    for segment in &mut segments {
        segment.start_seconds = round_ms(segment.start_seconds + offset);
        segment.end_seconds = round_ms(segment.end_seconds + offset);
    }
    Ok(AudioCaption {
        text,
        segments: Some(segments),
    })
}

fn json_object(content: &str) -> Option<Map<String, Value>> {
    let trimmed = content.trim();
    let unfenced = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|rest| rest.trim_end().strip_suffix("```"))
        .unwrap_or(trimmed);
    if let Ok(Value::Object(object)) = serde_json::from_str(unfenced.trim()) {
        return Some(object);
    }
    let start = unfenced.find('{')?;
    let end = unfenced.rfind('}')?;
    match serde_json::from_str(unfenced.get(start..=end)?) {
        Ok(Value::Object(object)) => Some(object),
        _ => None,
    }
}

/// Checks segment times relative to the sent audio (`length` seconds long
/// when known) and makes them cover it exactly: boundaries within a small
/// tolerance are snapped to the ends and to each other; anything else is a
/// result error, never repaired by inventing or stretching a segment.
pub(crate) fn place_segments(
    segments: &mut [AudioCaptionSegment],
    length: Option<f64>,
) -> Result<(), String> {
    let tolerance = length.map_or(0.5, |length| (length * 0.02).clamp(0.5, 2.0));
    for (index, segment) in segments.iter().enumerate() {
        if segment.end_seconds <= segment.start_seconds {
            return Err(format!(
                "segment {index} ends at {} s, not after its start at {} s",
                segment.end_seconds, segment.start_seconds
            ));
        }
    }
    for index in 1..segments.len() {
        if segments[index].start_seconds < segments[index - 1].start_seconds {
            return Err(format!(
                "segments are not in time order: segment {index} starts at {} s, before segment {} at {} s",
                segments[index].start_seconds,
                index - 1,
                segments[index - 1].start_seconds
            ));
        }
    }
    let last = segments.len() - 1;
    if let Some(length) = length {
        let end = segments[last].end_seconds;
        if end > length + tolerance {
            let percent_like = (99.0..=101.0).contains(&end) && length + tolerance < 99.0;
            return Err(if percent_like {
                format!(
                    "segment boundaries look like percentages, not seconds: they end at {end} for {} s of audio",
                    seconds_text(length)
                )
            } else {
                format!(
                    "segments end at {end} s, past the end of the {} s audio",
                    seconds_text(length)
                )
            });
        }
        if end < length - tolerance {
            return Err(format!(
                "segments stop at {end} s and leave the rest of the {} s audio undescribed",
                seconds_text(length)
            ));
        }
        segments[last].end_seconds = length;
    }
    if segments[0].start_seconds.abs() > tolerance {
        return Err(format!(
            "segments start at {} s, not at the start of the audio",
            segments[0].start_seconds
        ));
    }
    segments[0].start_seconds = 0.0;
    for index in 1..segments.len() {
        let previous_end = segments[index - 1].end_seconds;
        let gap = segments[index].start_seconds - previous_end;
        if gap.abs() > tolerance {
            return Err(format!(
                "segments {} and {index} leave a {} of {} s at {} s",
                index - 1,
                if gap > 0.0 { "gap" } else { "overlap" },
                seconds_text(gap.abs()),
                seconds_text(previous_end)
            ));
        }
        segments[index].start_seconds = previous_end;
    }
    if let Some(index) = segments
        .iter()
        .position(|segment| segment.end_seconds <= segment.start_seconds)
    {
        return Err(format!(
            "segment {index} has no length once its boundaries are aligned"
        ));
    }
    Ok(())
}

/// Checks a canonical `audio.caption` result (from any protocol client,
/// including another AICC): at least one candidate, non-empty text, and
/// either no segments anywhere or, in every candidate, at least one segment
/// with a positive length, in order and without gaps.
pub(crate) fn check_captions(value: &Value) -> Result<(), String> {
    let captions: Vec<AudioCaption> = serde_json::from_value(
        value.get("captions").cloned().unwrap_or(Value::Null),
    )
    .map_err(|error| format!("captions are malformed: {error}"))?;
    if captions.is_empty() {
        return Err("no caption candidates".into());
    }
    let segmented = captions[0].segments.is_some();
    for (index, caption) in captions.iter().enumerate() {
        if caption.text.trim().is_empty() {
            return Err(format!("candidate {index} has an empty description"));
        }
        if caption.segments.is_some() != segmented {
            return Err("some candidates have segments and some do not".into());
        }
        let Some(segments) = &caption.segments else {
            continue;
        };
        if segments.is_empty() {
            return Err(format!("candidate {index} has an empty segment list"));
        }
        for (position, segment) in segments.iter().enumerate() {
            if !(segment.start_seconds.is_finite()
                && segment.end_seconds.is_finite()
                && segment.start_seconds >= 0.0
                && segment.end_seconds > segment.start_seconds)
            {
                return Err(format!(
                    "candidate {index} segment {position} is not a positive time range"
                ));
            }
            if segment.text.trim().is_empty() {
                return Err(format!(
                    "candidate {index} segment {position} has no description"
                ));
            }
            if position > 0
                && (segment.start_seconds - segments[position - 1].end_seconds).abs() > 1e-6
            {
                return Err(format!(
                    "candidate {index} segments {} and {position} are not contiguous",
                    position - 1
                ));
            }
        }
    }
    Ok(())
}

fn round_ms(seconds: f64) -> f64 {
    (seconds * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{CodecLimits, MaterializedResource, ResolvedCredential};
    use buckyos_api::ResourceRef;
    use bytes::Bytes;
    use reqwest::header::HeaderMap;
    use reqwest::StatusCode;
    use std::collections::BTreeMap;
    use std::time::Duration;

    fn request(params: Value) -> AudioCaptionRequest {
        let mut value = json!({"exact_model": "futga-7b@local", "audio": audio_ref()});
        for (key, field) in params.as_object().unwrap() {
            value[key] = field.clone();
        }
        AudioCaptionRequest::from_json(value).unwrap()
    }

    fn audio_ref() -> ResourceRef {
        ResourceRef::base64("audio/wav".to_owned(), "UklGRg==".to_owned())
    }

    /// 16-bit mono PCM at 1 kHz, `seconds` long.
    fn wav(seconds: u32) -> Vec<u8> {
        let samples = vec![0u8; 2 * 1000 * seconds as usize];
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&(36 + samples.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend_from_slice(&1000u32.to_le_bytes());
        wav.extend_from_slice(&2000u32.to_le_bytes());
        wav.extend_from_slice(b"\x02\0\x10\0data");
        wav.extend_from_slice(&(samples.len() as u32).to_le_bytes());
        wav.extend_from_slice(&samples);
        wav
    }

    fn context(audio: Vec<u8>) -> CodecContext {
        let key = crate::resource::ResourceKey::from_ref(&audio_ref()).into_string();
        CodecContext {
            base_url: "http://127.0.0.1:8093/v1".to_owned(),
            state_coordinate: buckyos_api::ProviderStateCoordinate {
                provider_profile_id: "futga-local".into(),
                adapter_type: super::super::OPENAI_CHAT_COMPLETIONS_ADAPTER_ID.into(),
                origin_provider: "futga".into(),
                origin_model: "futga-7b".into(),
            },
            state_namespace: None,
            credential: Some(ResolvedCredential::bearer("secret://futga", "secret").unwrap()),
            resources: BTreeMap::from([(
                key,
                MaterializedResource::new(Bytes::from(audio), "audio/wav", None).unwrap(),
            )]),
            limits: CodecLimits {
                request_timeout: Duration::from_secs(120),
                max_request_bytes: 32 << 20,
                max_response_bytes: 32 << 20,
            },
        }
    }

    fn codec_input(request: AudioCaptionRequest) -> CodecInput {
        CodecInput {
            canonical_request: AiccCall::AudioCaption(request),
            resolved_parameters: BTreeMap::from([(
                "provider_model_id".to_owned(),
                json!("futga-7b"),
            )]),
        }
    }

    fn codec() -> Arc<dyn OperationCodec> {
        crate::protocol::builtin_codecs_for_test()
            .codec(
                super::super::OPENAI_CHAT_COMPLETIONS_ADAPTER_ID,
                super::super::OPENAI_CHAT_COMPLETIONS_OPERATION_ID,
                ApiType::AudioCaption,
            )
            .unwrap()
    }

    fn encode(input: &CodecInput, context: &CodecContext) -> ProtocolResultValue<HttpRequest> {
        codec().encode(&CodecCall {
            api_type: ApiType::AudioCaption,
            input,
            context,
        })
    }

    async fn decode(input: &CodecInput, body: Value) -> ProtocolResultValue<ProtocolExecution> {
        codec()
            .decode_with_input(
                HttpResponse {
                    status: StatusCode::OK,
                    headers: HeaderMap::new(),
                    body: Bytes::from(body.to_string()),
                    request_id: "req-1".to_owned(),
                    retry_after: None,
                },
                input,
            )
            .await
    }

    fn body(request: &HttpRequest) -> &Value {
        match &request.body {
            HttpBody::Json(value) => value,
            _ => panic!("JSON body expected"),
        }
    }

    fn completion(contents: &[&str]) -> Value {
        json!({
            "id": "chatcmpl-1",
            "object": "chat.completion",
            "choices": contents.iter().enumerate().map(|(index, content)| json!({
                "index": index,
                "message": {"role": "assistant", "content": content},
                "finish_reason": "stop"
            })).collect::<Vec<_>>(),
            "usage": {"prompt_tokens": 120, "completion_tokens": 40, "total_tokens": 160}
        })
    }

    fn settled(params: Value, audio: Vec<u8>) -> (CodecInput, CodecContext) {
        let mut input = codec_input(request(params));
        let context = context(audio);
        settle_time_range(&mut input, &context).unwrap();
        (input, context)
    }

    #[test]
    fn an_omitted_range_becomes_the_whole_audio_and_bad_ranges_are_request_errors() {
        let (input, _) = settled(json!({}), wav(60));
        let AiccCall::AudioCaption(request) = &input.canonical_request else {
            unreachable!()
        };
        assert_eq!(
            request.time_range,
            Some(TimeRange {
                start_seconds: 0.0,
                end_seconds: 60.0
            })
        );
        for (range, message) in [
            (json!({"start_seconds": 30, "end_seconds": 61}), "past the end of the 60 s audio"),
            (json!({"start_seconds": 60, "end_seconds": 70}), "only 60 s long"),
        ] {
            let mut input = codec_input(request_with_range(range));
            let error = settle_time_range(&mut input, &context(wav(60))).unwrap_err();
            assert!(error.contains(message), "{error}");
        }
        // A hair past the end is the end.
        let (input, _) = settled(
            json!({"time_range": {"start_seconds": 30, "end_seconds": 60.05}}),
            wav(60),
        );
        let AiccCall::AudioCaption(request) = &input.canonical_request else {
            unreachable!()
        };
        assert_eq!(request.time_range.as_ref().unwrap().end_seconds, 60.0);
        // Without a readable length a range cannot be checked or cut.
        let mut input = codec_input(request_with_range(
            json!({"start_seconds": 1, "end_seconds": 2}),
        ));
        let error = settle_time_range(&mut input, &context(b"fLaC\0\0\0\x22".to_vec()))
            .unwrap_err();
        assert!(error.contains("needs WAV or MP3"), "{error}");
    }

    fn request_with_range(range: Value) -> AudioCaptionRequest {
        request(json!({ "time_range": range }))
    }

    #[test]
    fn the_default_request_sends_the_whole_audio_and_asks_for_plain_text() {
        let audio = wav(20);
        let (input, context) = settled(json!({}), audio.clone());
        let wire = encode(&input, &context).unwrap();
        assert_eq!(wire.url, "http://127.0.0.1:8093/v1/chat/completions");
        assert_eq!(
            wire.headers.get("authorization").unwrap(),
            "Bearer secret"
        );
        let body = body(&wire);
        assert_eq!(body["model"], "futga-7b");
        assert!(body.get("n").is_none() && body.get("response_format").is_none());
        let parts = body["messages"][0]["content"].as_array().unwrap();
        assert_eq!(parts[0]["input_audio"]["format"], "wav");
        assert_eq!(
            STANDARD
                .decode(parts[0]["input_audio"]["data"].as_str().unwrap())
                .unwrap(),
            audio
        );
        let text = parts[1]["text"].as_str().unwrap();
        assert!(text.starts_with(TASK) && text.contains(SHORT) && text.ends_with(PLAIN_REPLY));
        assert!(!text.contains("Language:"));
    }

    #[test]
    fn a_range_is_cut_out_and_the_prompt_states_the_segment_task() {
        let (input, context) = settled(
            json!({
                "time_range": {"start_seconds": 30, "end_seconds": 50},
                "style": "dense",
                "language": "zh-CN",
                "n": 2,
                "return_segments": true
            }),
            wav(60),
        );
        let wire = encode(&input, &context).unwrap();
        let body = body(&wire);
        assert_eq!(body["n"], 2);
        assert_eq!(body["response_format"]["json_schema"]["name"], RESPONSE_SCHEMA_NAME);
        let parts = body["messages"][0]["content"].as_array().unwrap();
        let sent = STANDARD
            .decode(parts[0]["input_audio"]["data"].as_str().unwrap())
            .unwrap();
        let facts = crate::media::probe(&sent).unwrap();
        assert!((facts.duration_seconds.unwrap() - 20.0).abs() < 1e-9);
        let text = parts[1]["text"].as_str().unwrap();
        assert!(text.contains(DENSE));
        assert!(text.contains("Language: write every description in zh-CN."));
        assert!(text.contains("which is 20 seconds long"));
        assert!(text.ends_with(JSON_REPLY));
    }

    #[test]
    fn unknown_provider_parameters_and_unsupported_audio_are_refused() {
        let (mut input, wav_context) = settled(json!({}), wav(5));
        input
            .resolved_parameters
            .insert("temperature".to_owned(), json!(0.2));
        assert!(encode(&input, &wav_context).is_err());
        let mut input = codec_input(request(json!({})));
        let mut context = context(b"not audio".to_vec());
        let key = context.resources.keys().next().unwrap().clone();
        context.resources.insert(
            key,
            MaterializedResource::new(Bytes::from_static(b"\0\0"), "video/x-msvideo", None)
                .unwrap(),
        );
        settle_time_range(&mut input, &context).unwrap();
        let error = encode(&input, &context).unwrap_err();
        assert!(error.to_string().contains("video/x-msvideo"), "{error}");
    }

    #[tokio::test]
    async fn segments_land_on_the_source_time_axis() {
        let (input, _) = settled(
            json!({"time_range": {"start_seconds": 30, "end_seconds": 50}, "return_segments": true}),
            wav(60),
        );
        // A model that answers in seconds from the start of the excerpt:
        // 0%, 60% and 100% of the 20 s excerpt.
        let reply = json!({"text": "Low strings, then brass.", "segments": [
            {"start_seconds": 0, "end_seconds": 12, "text": "Low strings repeat."},
            {"start_seconds": 12, "end_seconds": 20, "text": "Brass and drums enter."}
        ]})
        .to_string();
        let ProtocolExecution::Immediate(output) =
            decode(&input, completion(&[&reply])).await.unwrap()
        else {
            panic!("immediate result expected")
        };
        assert_eq!(
            output.value,
            json!({"captions": [{"text": "Low strings, then brass.", "segments": [
                {"start_seconds": 30.0, "end_seconds": 42.0, "text": "Low strings repeat."},
                {"start_seconds": 42.0, "end_seconds": 50.0, "text": "Brass and drums enter."}
            ]}]})
        );
        assert_eq!(output.usage.as_ref().unwrap().input_tokens, Some(120));
        output.validate_canonical_type(ApiType::AudioCaption).unwrap();
    }

    #[tokio::test]
    async fn candidates_are_independent_and_plain_text_omits_segments() {
        let (input, _) = settled(
            json!({"n": 2, "return_segments": true, "time_range": {"start_seconds": 0, "end_seconds": 20}}),
            wav(20),
        );
        let one = json!({"text": "Steady piano.", "segments": [
            {"start_seconds": 0, "end_seconds": 20, "text": "Piano throughout."}]})
        .to_string();
        // Fenced JSON, small drift at the boundaries.
        let two = format!(
            "```json\n{}\n```",
            json!({"text": "Piano, then a lift.", "segments": [
                {"start_seconds": 0.2, "end_seconds": 9.8, "text": "Quiet piano."},
                {"start_seconds": 10.1, "end_seconds": 19.7, "text": "Strings lift it."}]})
        );
        let ProtocolExecution::Immediate(output) =
            decode(&input, completion(&[&one, &two])).await.unwrap()
        else {
            panic!()
        };
        let captions = output.value["captions"].as_array().unwrap();
        assert_eq!(captions.len(), 2);
        assert_eq!(captions[0]["segments"].as_array().unwrap().len(), 1);
        assert_eq!(
            captions[1]["segments"],
            json!([
                {"start_seconds": 0.0, "end_seconds": 9.8, "text": "Quiet piano."},
                {"start_seconds": 9.8, "end_seconds": 20.0, "text": "Strings lift it."}
            ])
        );
        assert!(decode(&input, completion(&[&one])).await.is_err(), "2 requested");

        let (plain, _) = settled(json!({}), wav(20));
        let ProtocolExecution::Immediate(output) =
            decode(&plain, completion(&["  Soft piano with light strings.\n"]))
                .await
                .unwrap()
        else {
            panic!()
        };
        assert_eq!(
            output.value,
            json!({"captions": [{"text": "Soft piano with light strings."}]})
        );
    }

    #[tokio::test]
    async fn a_summary_without_segments_reversed_or_unclear_units_are_result_errors() {
        let (input, _) = settled(
            json!({"time_range": {"start_seconds": 30, "end_seconds": 50}, "return_segments": true}),
            wav(60),
        );
        for (reply, expected) in [
            (json!({"text": "Strings, then brass.", "segments": []}).to_string(), "gave none"),
            ("Strings, then brass.".to_owned(), "not the requested JSON"),
            (
                json!({"text": "x", "segments": [
                    {"start_seconds": 12, "end_seconds": 20, "text": "b"},
                    {"start_seconds": 0, "end_seconds": 12, "text": "a"}]})
                .to_string(),
                "not in time order",
            ),
            (
                json!({"text": "x", "segments": [
                    {"start_seconds": 12, "end_seconds": 0, "text": "a"}]})
                .to_string(),
                "not after its start",
            ),
            (
                json!({"text": "x", "segments": [
                    {"start_seconds": 0, "end_seconds": 60, "text": "a"},
                    {"start_seconds": 60, "end_seconds": 100, "text": "b"}]})
                .to_string(),
                "look like percentages",
            ),
            (
                json!({"text": "x", "segments": [
                    {"start_seconds": 0, "end_seconds": 8, "text": "a"},
                    {"start_seconds": 12, "end_seconds": 20, "text": "b"}]})
                .to_string(),
                "gap of 4 s",
            ),
            (
                json!({"text": "x", "segments": [
                    {"start_seconds": 0, "end_seconds": 10, "text": "a"}]})
                .to_string(),
                "undescribed",
            ),
        ] {
            let error = decode(&input, completion(&[&reply])).await.unwrap_err();
            assert!(error.to_string().contains(expected), "{expected}: {error}");
        }
    }

    #[test]
    fn canonical_results_from_any_client_are_checked() {
        assert!(check_captions(&json!({"captions": [{"text": "Calm piano."}]})).is_ok());
        for invalid in [
            json!({"captions": []}),
            json!({"captions": [{"text": " "}]}),
            json!({"captions": [{"text": "a", "segments": []}]}),
            json!({"captions": [{"text": "a", "segments": [
                {"start_seconds": 30, "end_seconds": 42, "text": "x"},
                {"start_seconds": 43, "end_seconds": 50, "text": "y"}]}]}),
            json!({"captions": [{"text": "a", "segments": [
                {"start_seconds": 0, "end_seconds": 5, "text": "x"}]}, {"text": "b"}]}),
        ] {
            assert!(check_captions(&invalid).is_err(), "{invalid}");
        }
    }
}
