//! OpenAI family: Images (generations, edits) and Audio (speech,
//! transcriptions). Same strict rules as Chat Completions: every field is
//! mapped, accepted only at the value that changes nothing, ignored (an
//! end-user identifier) or refused with a 400 that names it.
//!
//! Uploaded files are passed to AICC as inline resources (base64), so AICC's
//! inline limit applies to each. Results are read back from AICC (the same
//! objects `artifact/open` serves) and returned whole: images as `b64_json`,
//! speech as the audio bytes.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use buckyos_api::{
    AiOutputOptions, AiUsage, AudioSpeechRecognitionRequest, AudioSpeechRecognitionResponse,
    AudioTextToSpeechRequest, ImageInpaintRequest, ImageToImageRequest, MaskSemantics, ResourceRef,
    TextToImageInvokeRequest, VoiceSpec, VOICE_REF_PREFIX,
};
use serde_json::{json, Map, Value};

use super::form::{FormFile, RequestBody};
use super::openai::{
    as_str, check_status, decode_model, get, opt_number_in, opt_str, req_str, rule, rule_for,
    ParamKind, ParamRule, NOT_STREAMING,
};
use super::{
    normalized, read_output, rpc_error, Call, ProtocolBackend, RequestFacts, ServerError,
    ServerReply,
};

use ParamKind::{DefaultOnly, Ignored, Mapped, Refused};

const MODEL_DOC: &str = "`exact_model`：只接受精确模型名，其它值 404";
const END_USER: &str = "最终用户标识，不传给 Provider";
const BASE64_ONLY: &str = "AICC returns images as base64 (`b64_json`); only `b64_json` is accepted";
const NO_ANIMATION: &str = "AICC does not map animated or vector image output";

/// `POST /images/generations` (openai-python `image_generate_params.py`, 2026-11).
pub(crate) const IMAGES_GENERATIONS_PARAMS: &[ParamRule] = &[
    rule("model", Mapped, MODEL_DOC, ""),
    rule("prompt", Mapped, "`prompt`", ""),
    rule("n", Mapped, "`n`（1–10）", ""),
    rule(
        "size",
        Mapped,
        "`size`：`WxH` 或 `auto`，AICC 统一写法后按模型检查",
        "",
    ),
    rule("quality", Mapped, "`quality`，原值交给模型", ""),
    rule("style", Mapped, "`style`，原值交给模型", ""),
    rule(
        "output_format",
        Mapped,
        "`output.media_type`：`png`、`jpeg`、`webp`",
        "",
    ),
    rule(
        "response_format",
        DefaultOnly,
        "`b64_json`：结果只以 base64 返回",
        BASE64_ONLY,
    ),
    rule(
        "background",
        DefaultOnly,
        "`auto`",
        "AICC does not map the background; only `auto` is accepted",
    ),
    rule(
        "moderation",
        DefaultOnly,
        "`auto`",
        "AICC does not map moderation; only `auto` is accepted",
    ),
    rule(
        "output_compression",
        DefaultOnly,
        "`100`",
        "AICC does not map output compression; only 100 is accepted",
    ),
    rule(
        "partial_images",
        DefaultOnly,
        "`0`：只用于流式",
        NOT_STREAMING,
    ),
    rule(
        "stream",
        DefaultOnly,
        "`false`：AICC 不支持流式",
        NOT_STREAMING,
    ),
    rule("user", Ignored, END_USER, ""),
    rule("safety_identifier", Ignored, END_USER, ""),
    rule("complexity", Refused, "AICC 没有这个字段", NO_ANIMATION),
    rule("frame_count", Refused, "AICC 不生成动图", NO_ANIMATION),
    rule(
        "frame_duration_ms",
        Refused,
        "AICC 不生成动图",
        NO_ANIMATION,
    ),
    rule("svg", Refused, "AICC 不生成矢量图", NO_ANIMATION),
];

/// `POST /images/edits`, `multipart/form-data` (`image_edit_params.py`).
pub(crate) const IMAGES_EDITS_PARAMS: &[ParamRule] = &[
    rule("model", Mapped, MODEL_DOC, ""),
    rule("prompt", Mapped, "`prompt`", ""),
    rule(
        "image",
        Mapped,
        "`image.img2img` 的 `images`（多张用 `image[]`）；带 `mask` 时只能一张，走 `image.inpaint`",
        "",
    ),
    rule(
        "mask",
        Mapped,
        "`image.inpaint` 的 `mask`，透明处是要改的区域（`alpha_zero_is_edit_area`）",
        "",
    ),
    rule("size", Mapped, "`output.size`", ""),
    rule(
        "quality",
        Mapped,
        "`quality`；带 `mask` 时只接受 `auto`",
        "",
    ),
    rule(
        "output_format",
        Mapped,
        "`output.media_type`：`png`、`jpeg`、`webp`",
        "",
    ),
    rule(
        "n",
        DefaultOnly,
        "`1`",
        "AICC image edits return one image; only 1 is accepted",
    ),
    rule(
        "input_fidelity",
        DefaultOnly,
        "`low`",
        "AICC does not map input fidelity; only `low` is accepted",
    ),
    rule(
        "response_format",
        DefaultOnly,
        "`b64_json`：结果只以 base64 返回",
        BASE64_ONLY,
    ),
    rule(
        "background",
        DefaultOnly,
        "`auto`",
        "AICC does not map the background; only `auto` is accepted",
    ),
    rule(
        "output_compression",
        DefaultOnly,
        "`100`",
        "AICC does not map output compression; only 100 is accepted",
    ),
    rule(
        "partial_images",
        DefaultOnly,
        "`0`：只用于流式",
        NOT_STREAMING,
    ),
    rule(
        "stream",
        DefaultOnly,
        "`false`：AICC 不支持流式",
        NOT_STREAMING,
    ),
    rule("user", Ignored, END_USER, ""),
    rule("safety_identifier", Ignored, END_USER, ""),
    rule("complexity", Refused, "AICC 没有这个字段", NO_ANIMATION),
    rule("frame_count", Refused, "AICC 不生成动图", NO_ANIMATION),
    rule(
        "frame_duration_ms",
        Refused,
        "AICC 不生成动图",
        NO_ANIMATION,
    ),
    rule(
        "markup",
        Refused,
        "AICC 没有这个字段",
        "AICC does not map markup images",
    ),
    rule("svg", Refused, "AICC 不生成矢量图", NO_ANIMATION),
];

/// `POST /audio/speech` (`speech_create_params.py`).
pub(crate) const AUDIO_SPEECH_PARAMS: &[ParamRule] = &[
    rule("model", Mapped, MODEL_DOC, ""),
    rule("input", Mapped, "`text`", ""),
    rule("voice", Mapped, "`voice`：预置音色名按 AICC 的 OpenAI 音色画像换成 `gender` + `style`（画像相同的 `ash` 与 `verse`、`coral` 与 `nova` 分别得到后者）；`vref_…` 或 `{\"id\": \"vref_…\"}` 是个人音色 `voice_ref`", ""),
    rule("instructions", Mapped, "`voice.instructions`", ""),
    rule("response_format", Mapped, "`output.media_type`：`mp3`（默认）、`opus`、`aac`、`flac`、`wav`、`pcm`", ""),
    rule("speed", Mapped, "`speed`（0.25–4）", ""),
    rule("stream_format", DefaultOnly, "`audio`", NOT_STREAMING),
];

/// `POST /audio/transcriptions`, `multipart/form-data`
/// (`transcription_create_params.py`).
pub(crate) const AUDIO_TRANSCRIPTIONS_PARAMS: &[ParamRule] = &[
    rule("model", Mapped, MODEL_DOC, ""),
    rule("file", Mapped, "`audio`，以内联资源交给 AICC", ""),
    rule("language", Mapped, "`language`", ""),
    rule("response_format", Mapped, "`json`（默认）、`text`、`verbose_json`、`srt`、`vtt`：后三种要分段时间（`timestamps = segment`）；`diarized_json` 是 `diarization = true`", ""),
    rule("timestamp_granularities", DefaultOnly, "`[\"segment\"]`，只和 `verbose_json` 一起", "AICC returns segment timestamps; only [\"segment\"] is accepted, with `verbose_json`"),
    rule("temperature", DefaultOnly, "`0`", "AICC does not map the sampling temperature of speech recognition; only 0 is accepted"),
    rule("chunking_strategy", DefaultOnly, "`auto`", "AICC decides how the audio is split; only `auto` is accepted"),
    rule("stream", DefaultOnly, "`false`：AICC 不支持流式", NOT_STREAMING),
    rule("prompt", Refused, "AICC 的语音识别不带提示文本", "AICC speech recognition takes no prompt"),
    rule("include", Refused, "AICC 不返回 logprobs", "AICC does not return log probabilities"),
    rule("known_speaker_names", Refused, "AICC 没有已知说话人", "AICC does not take known speakers"),
    rule("known_speaker_references", Refused, "AICC 没有已知说话人", "AICC does not take known speakers"),
    rule("keywords", Refused, "AICC 没有这个字段", "AICC does not map keywords"),
    rule("languages", Refused, "用 `language`", "AICC takes one `language`"),
];

// ---------------------------------------------------------------------------
// Fields of a JSON or multipart body. A multipart body carries text, so a
// number may also be its decimal string.

/// Unknown and refused parameters (fields and files alike). An ignored
/// parameter must be a string.
pub(super) fn check_body(body: &RequestBody, rules: &[ParamRule]) -> Result<(), ServerError> {
    for name in body.names() {
        let Some(rule) = rules.iter().find(|rule| rule.name == name) else {
            return Err(ServerError::unknown_parameter(name));
        };
        let present = body.fields.get(name).is_some_and(|value| !value.is_null())
            || !body.files(name).is_empty();
        if rule.kind == Refused && present {
            return Err(ServerError::unsupported_parameter(name, rule.reason));
        }
        if rule.kind == Ignored {
            if let Some(value) = get(&body.fields, name) {
                as_str(value, name)?;
            }
        }
    }
    Ok(())
}

/// A field that must be text, not a file.
pub(super) fn no_file(body: &RequestBody, name: &str) -> Result<(), ServerError> {
    if body.files(name).is_empty() {
        Ok(())
    } else {
        Err(ServerError::invalid_type(name, "text, not a file"))
    }
}

pub(super) fn opt_number(map: &Map<String, Value>, key: &str) -> Result<Option<f64>, ServerError> {
    get(map, key)
        .map(|value| {
            value
                .as_f64()
                .or_else(|| {
                    value
                        .as_str()
                        .and_then(|text| text.trim().parse::<f64>().ok())
                })
                .filter(|number| number.is_finite())
                .ok_or_else(|| ServerError::invalid_type(key, "a number"))
        })
        .transpose()
}

pub(super) fn opt_integer(map: &Map<String, Value>, key: &str) -> Result<Option<i64>, ServerError> {
    get(map, key)
        .map(|value| {
            value
                .as_i64()
                .or_else(|| {
                    value
                        .as_str()
                        .and_then(|text| text.trim().parse::<i64>().ok())
                })
                .ok_or_else(|| ServerError::invalid_type(key, "an integer"))
        })
        .transpose()
}

pub(super) fn opt_flag(map: &Map<String, Value>, key: &str) -> Result<Option<bool>, ServerError> {
    get(map, key)
        .map(|value| match value {
            Value::Bool(flag) => Ok(*flag),
            Value::String(text) if text == "true" => Ok(true),
            Value::String(text) if text == "false" => Ok(false),
            _ => Err(ServerError::invalid_type(key, "a boolean")),
        })
        .transpose()
}

/// `stream` must be false or absent.
pub(super) fn no_stream(map: &Map<String, Value>) -> Result<(), ServerError> {
    if opt_flag(map, "stream")? == Some(true) {
        return Err(ServerError::stream_not_supported());
    }
    Ok(())
}

/// A text parameter accepted only at `default`.
pub(super) fn default_text(
    map: &Map<String, Value>,
    rules: &[ParamRule],
    key: &str,
    default: &str,
) -> Result<(), ServerError> {
    if let Some(value) = opt_str(map, key, "")? {
        if value != default {
            return Err(ServerError::unsupported_value(
                key,
                rule_for(rules, key).reason,
            ));
        }
    }
    Ok(())
}

/// A numeric parameter accepted only at `default`.
pub(super) fn default_number(
    map: &Map<String, Value>,
    rules: &[ParamRule],
    key: &str,
    default: f64,
) -> Result<(), ServerError> {
    if opt_number(map, key)?.is_some_and(|value| value != default) {
        return Err(ServerError::unsupported_value(
            key,
            rule_for(rules, key).reason,
        ));
    }
    Ok(())
}

/// The media type of an uploaded file: its part's `Content-Type`, else
/// from the file name, else `fallback`.
pub(super) fn file_mime(file: &FormFile, fallback: &str) -> String {
    let declared = file
        .content_type
        .as_deref()
        .map(|value| {
            value
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
        })
        .filter(|value| !value.is_empty() && value != "application/octet-stream");
    if let Some(declared) = declared {
        return declared;
    }
    let extension = file
        .filename
        .as_deref()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, extension)| extension.to_ascii_lowercase());
    match extension.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("mp3" | "mpga" | "mpeg") => "audio/mpeg",
        Some("wav") => "audio/wav",
        Some("m4a") => "audio/mp4",
        Some("ogg" | "oga") => "audio/ogg",
        Some("flac") => "audio/flac",
        Some("webm") => "audio/webm",
        Some("mp4") => "video/mp4",
        Some("mov") => "video/quicktime",
        _ => fallback,
    }
    .to_string()
}

pub(super) fn inline(file: &FormFile, fallback_mime: &str) -> ResourceRef {
    ResourceRef::base64(file_mime(file, fallback_mime), STANDARD.encode(&file.data))
}

/// The one file of `name`; `required` makes a missing one a 400.
pub(super) fn one_file<'a>(
    body: &'a RequestBody,
    name: &str,
    required: bool,
) -> Result<Option<&'a FormFile>, ServerError> {
    if get(&body.fields, name).is_some() {
        return Err(ServerError::invalid_type(name, "a file"));
    }
    match body.files(name).as_slice() {
        [] if required => Err(ServerError::missing_parameter(name)),
        [] => Ok(None),
        [file] => Ok(Some(file)),
        _ => Err(ServerError::invalid_value(
            name,
            "only one file is accepted.",
        )),
    }
}

fn image_media_type(format: Option<&str>) -> Result<Option<String>, ServerError> {
    match format {
        None => Ok(None),
        Some("png") => Ok(Some("image/png".into())),
        Some("jpeg" | "jpg") => Ok(Some("image/jpeg".into())),
        Some("webp") => Ok(Some("image/webp".into())),
        Some("gif" | "svg") => Err(ServerError::unsupported_value(
            "output_format",
            "AICC returns png, jpeg or webp images.",
        )),
        Some(other) => Err(ServerError::invalid_value(
            "output_format",
            format!("`{other}` is not an image format."),
        )),
    }
}

fn image_format_name(mime: &str) -> Option<&'static str> {
    match mime.split(';').next().unwrap_or("").trim() {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpeg"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

/// Image parameters accepted only at their default (both endpoints).
fn image_defaults(map: &Map<String, Value>, rules: &[ParamRule]) -> Result<(), ServerError> {
    no_stream(map)?;
    default_text(map, rules, "response_format", "b64_json")?;
    default_text(map, rules, "background", "auto")?;
    default_number(map, rules, "output_compression", 100.0)?;
    default_number(map, rules, "partial_images", 0.0)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Images.

pub(crate) async fn images_generations<H: ProtocolBackend + ?Sized>(
    handler: &H,
    call: Call<'_>,
) -> Result<ServerReply, ServerError> {
    let rules = IMAGES_GENERATIONS_PARAMS;
    let body = call.read_body(false, true)?;
    check_body(&body, rules)?;
    let map = &body.fields;
    let model = decode_model(map)?;
    image_defaults(map, rules)?;
    default_text(map, rules, "moderation", "auto")?;
    let mut request = TextToImageInvokeRequest::new(model.clone(), req_str(map, "prompt", "")?);
    if let Some(n) = opt_integer(map, "n")? {
        if !(1..=10).contains(&n) {
            return Err(ServerError::invalid_value(
                "n",
                format!("{n} is outside 1 to 10."),
            ));
        }
        request.n = Some(n as u32);
    }
    request.size = opt_str(map, "size", "")?.map(str::to_string);
    request.quality = opt_str(map, "quality", "")?.map(str::to_string);
    request.style = opt_str(map, "style", "")?.map(str::to_string);
    if let Some(media_type) = image_media_type(opt_str(map, "output_format", "")?)? {
        request.output = Some(AiOutputOptions {
            media_type: Some(media_type),
            ..AiOutputOptions::default()
        });
    }
    request.idempotency_key = call.idempotency_key.clone();
    let facts = RequestFacts {
        model: Some(&model),
        input_param: Some("prompt"),
    };
    let request = normalized(
        request,
        TextToImageInvokeRequest::from_json,
        facts,
        call.now_ms,
    )?;
    let response = handler
        .handle_images_generate(request, call.ctx.clone())
        .await
        .map_err(|error| rpc_error(&error, facts, call.now_ms))?;
    check_status(
        response.status,
        response.error.as_ref(),
        &response.task_id,
        facts,
        call.now_ms,
    )?;
    encode_images(handler, &call, &response.images, response.usage.as_ref()).await
}

pub(crate) async fn images_edits<H: ProtocolBackend + ?Sized>(
    handler: &H,
    call: Call<'_>,
) -> Result<ServerReply, ServerError> {
    let rules = IMAGES_EDITS_PARAMS;
    let body = call.read_body(true, false)?;
    check_body(&body, rules)?;
    let map = &body.fields;
    for name in ["model", "prompt", "size", "quality", "output_format", "n"] {
        no_file(&body, name)?;
    }
    let model = decode_model(map)?;
    image_defaults(map, rules)?;
    default_number(map, rules, "n", 1.0)?;
    default_text(map, rules, "input_fidelity", "low")?;
    let prompt = req_str(map, "prompt", "")?.to_string();
    if get(map, "image").is_some() {
        return Err(ServerError::invalid_type("image", "a file"));
    }
    let images = body.files("image");
    if images.is_empty() {
        return Err(ServerError::missing_parameter("image"));
    }
    let images = images
        .into_iter()
        .map(|file| inline(file, "image/png"))
        .collect::<Vec<_>>();
    let mask = one_file(&body, "mask", false)?.map(|file| inline(file, "image/png"));
    let quality = opt_str(map, "quality", "")?.map(str::to_string);
    let output = {
        let size = opt_str(map, "size", "")?.map(str::to_string);
        let media_type = image_media_type(opt_str(map, "output_format", "")?)?;
        (size.is_some() || media_type.is_some()).then(|| AiOutputOptions {
            media_type,
            size,
            ..AiOutputOptions::default()
        })
    };
    let facts = RequestFacts {
        model: Some(&model),
        input_param: Some("image"),
    };
    let ctx = call.ctx.clone();
    let response = match mask {
        Some(mask) => {
            if images.len() != 1 {
                return Err(ServerError::unsupported_value(
                    "image",
                    "with a mask AICC edits one image; send a single image.",
                ));
            }
            if quality.as_deref().is_some_and(|quality| quality != "auto") {
                return Err(ServerError::unsupported_value(
                    "quality",
                    "AICC image inpainting has no quality setting; only `auto` is accepted with a mask.",
                ));
            }
            let mut request = ImageInpaintRequest::new(
                model.clone(),
                images.into_iter().next().expect("one image"),
                mask,
                prompt,
            );
            request.mask_semantics = Some(MaskSemantics::AlphaZeroIsEditArea);
            request.output = output;
            request.idempotency_key = call.idempotency_key.clone();
            let request = normalized(request, ImageInpaintRequest::from_json, facts, call.now_ms)?;
            let response = handler
                .handle_image_inpaint(request, ctx)
                .await
                .map_err(|error| rpc_error(&error, facts, call.now_ms))?;
            (
                response.status,
                response.error,
                response.task_id,
                response.images,
                response.usage,
            )
        }
        None => {
            let mut request = ImageToImageRequest::new(model.clone(), images, prompt);
            request.quality = quality;
            request.output = output;
            request.idempotency_key = call.idempotency_key.clone();
            let request = normalized(request, ImageToImageRequest::from_json, facts, call.now_ms)?;
            let response = handler
                .handle_image_to_image(request, ctx)
                .await
                .map_err(|error| rpc_error(&error, facts, call.now_ms))?;
            (
                response.status,
                response.error,
                response.task_id,
                response.images,
                response.usage,
            )
        }
    };
    let (status, error, task_id, images, usage) = response;
    check_status(status, error.as_ref(), &task_id, facts, call.now_ms)?;
    encode_images(handler, &call, &images, usage.as_ref()).await
}

/// `{"created", "data": [{"b64_json"}], "output_format", "usage"}`.
async fn encode_images<H: ProtocolBackend + ?Sized>(
    handler: &H,
    call: &Call<'_>,
    images: &[ResourceRef],
    usage: Option<&AiUsage>,
) -> Result<ServerReply, ServerError> {
    if images.is_empty() {
        return Err(ServerError::bad_gateway(
            "invalid_response",
            "AICC returned no image.",
        ));
    }
    let mut data = Vec::new();
    let mut formats = Vec::new();
    for image in images {
        let (mime, bytes) = read_output(handler, image, &call.ctx).await?;
        formats.push(mime.as_deref().and_then(image_format_name));
        data.push(json!({"b64_json": STANDARD.encode(bytes)}));
    }
    let mut body = json!({"created": call.now_ms / 1000, "data": data});
    if let Some(Some(format)) = formats.first() {
        if formats.iter().all(|other| other == &Some(*format)) {
            body["output_format"] = json!(format);
        }
    }
    if let Some(usage) =
        usage.filter(|usage| usage.input_tokens.is_some() || usage.output_tokens.is_some())
    {
        let input = usage.input_tokens.unwrap_or(0);
        let output = usage.output_tokens.unwrap_or(0);
        let mut encoded = json!({
            "input_tokens": input,
            "output_tokens": output,
            "total_tokens": usage.total_tokens.unwrap_or(input.saturating_add(output)),
        });
        if let Some(image_tokens) = usage.image_input_tokens {
            encoded["input_tokens_details"] = json!({
                "image_tokens": image_tokens,
                "text_tokens": input.saturating_sub(image_tokens),
            });
        }
        body["usage"] = encoded;
    }
    Ok(ServerReply::ok(body))
}

// ---------------------------------------------------------------------------
// Speech.

fn speech_media_type(format: &str) -> Result<&'static str, ServerError> {
    match format {
        "mp3" => Ok("audio/mpeg"),
        "opus" => Ok("audio/opus"),
        "aac" => Ok("audio/aac"),
        "flac" => Ok("audio/flac"),
        "wav" => Ok("audio/wav"),
        "pcm" => Ok("audio/pcm"),
        other => Err(ServerError::invalid_value(
            "response_format",
            format!("`{other}` is not a speech format."),
        )),
    }
}

/// `voice`: a preset name becomes the gender and style of its profile; a
/// `vref_…` reference (or `{"id": "vref_…"}`) is the caller's personal voice.
pub(super) fn decode_voice(value: &Value) -> Result<VoiceSpec, ServerError> {
    let (name, path) = match value {
        Value::String(name) => (name.as_str(), "voice"),
        Value::Object(map) => {
            super::openai::check_keys(map, &["id"], "voice")?;
            (req_str(map, "id", "voice")?, "voice.id")
        }
        _ => return Err(ServerError::invalid_type("voice", "a string or an object")),
    };
    if name.starts_with(VOICE_REF_PREFIX) {
        buckyos_api::validate_voice_ref(name).map_err(|_| {
            ServerError::invalid_value(path, "is not a voice reference AICC issued.")
        })?;
        return Ok(VoiceSpec {
            voice_ref: Some(name.to_string()),
            ..VoiceSpec::default()
        });
    }
    if path == "voice.id" {
        return Err(ServerError::invalid_value(
            path,
            "a custom voice must be a personal voice reference (`vref_…`).",
        ));
    }
    let (gender, style) = crate::canonical::openai_voice_profile(name).ok_or_else(|| {
        ServerError::invalid_value(path, format!("`{name}` is not a voice AICC knows."))
    })?;
    Ok(VoiceSpec {
        gender: Some(gender),
        style: Some(style),
        ..VoiceSpec::default()
    })
}

pub(crate) async fn audio_speech<H: ProtocolBackend + ?Sized>(
    handler: &H,
    call: Call<'_>,
) -> Result<ServerReply, ServerError> {
    let rules = AUDIO_SPEECH_PARAMS;
    let body = call.read_body(false, true)?;
    check_body(&body, rules)?;
    let map = &body.fields;
    let model = decode_model(map)?;
    default_text(map, rules, "stream_format", "audio")?;
    let text = req_str(map, "input", "")?;
    if text.is_empty() {
        return Err(ServerError::invalid_value("input", "must not be empty."));
    }
    let mut voice =
        decode_voice(get(map, "voice").ok_or_else(|| ServerError::missing_parameter("voice"))?)?;
    voice.instructions = opt_str(map, "instructions", "")?
        .filter(|instructions| !instructions.is_empty())
        .map(str::to_string);
    let format = opt_str(map, "response_format", "")?.unwrap_or("mp3");
    let media_type = speech_media_type(format)?;
    let mut request = AudioTextToSpeechRequest::new(model.clone(), text.to_string(), voice);
    request.speed = opt_number_in(map, "speed", 0.25, 4.0)?;
    request.output = Some(AiOutputOptions {
        media_type: Some(media_type.to_string()),
        ..AiOutputOptions::default()
    });
    request.idempotency_key = call.idempotency_key.clone();
    let facts = RequestFacts {
        model: Some(&model),
        input_param: Some("input"),
    };
    let request = normalized(
        request,
        AudioTextToSpeechRequest::from_json,
        facts,
        call.now_ms,
    )?;
    let response = handler
        .handle_audio_text_to_speech(request, call.ctx.clone())
        .await
        .map_err(|error| rpc_error(&error, facts, call.now_ms))?;
    check_status(
        response.status,
        response.error.as_ref(),
        &response.task_id,
        facts,
        call.now_ms,
    )?;
    let audio = response
        .audio
        .as_ref()
        .ok_or_else(|| ServerError::bad_gateway("invalid_response", "AICC returned no audio."))?;
    let (mime, bytes) = read_output(handler, audio, &call.ctx).await?;
    Ok(ServerReply::bytes(
        mime.unwrap_or_else(|| media_type.to_string()),
        bytes,
    ))
}

// ---------------------------------------------------------------------------
// Transcriptions.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TranscriptFormat {
    Json,
    Text,
    VerboseJson,
    Srt,
    Vtt,
    DiarizedJson,
}

impl TranscriptFormat {
    fn parse(value: &str) -> Result<Self, ServerError> {
        Ok(match value {
            "json" => Self::Json,
            "text" => Self::Text,
            "verbose_json" => Self::VerboseJson,
            "srt" => Self::Srt,
            "vtt" => Self::Vtt,
            "diarized_json" => Self::DiarizedJson,
            other => {
                return Err(ServerError::invalid_value(
                    "response_format",
                    format!("`{other}` is not a transcription format."),
                ))
            }
        })
    }

    fn needs_segments(self) -> bool {
        matches!(
            self,
            Self::VerboseJson | Self::Srt | Self::Vtt | Self::DiarizedJson
        )
    }
}

pub(crate) async fn audio_transcriptions<H: ProtocolBackend + ?Sized>(
    handler: &H,
    call: Call<'_>,
) -> Result<ServerReply, ServerError> {
    let rules = AUDIO_TRANSCRIPTIONS_PARAMS;
    let body = call.read_body(true, false)?;
    check_body(&body, rules)?;
    let map = &body.fields;
    for name in [
        "model",
        "language",
        "response_format",
        "temperature",
        "chunking_strategy",
    ] {
        no_file(&body, name)?;
    }
    let model = decode_model(map)?;
    no_stream(map)?;
    default_number(map, rules, "temperature", 0.0)?;
    default_text(map, rules, "chunking_strategy", "auto")?;
    let format = TranscriptFormat::parse(opt_str(map, "response_format", "")?.unwrap_or("json"))?;
    if let Some(granularities) = get(map, "timestamp_granularities") {
        let items = match granularities {
            Value::Array(items) => items.clone(),
            other => vec![other.clone()],
        };
        let segment_only = items.len() == 1 && items[0].as_str() == Some("segment");
        if !segment_only || format != TranscriptFormat::VerboseJson {
            return Err(ServerError::unsupported_value(
                "timestamp_granularities",
                rule_for(rules, "timestamp_granularities").reason,
            ));
        }
    }
    let file = one_file(&body, "file", true)?.expect("required");
    let mut request = AudioSpeechRecognitionRequest::new(model.clone(), inline(file, "audio/mpeg"));
    request.language = opt_str(map, "language", "")?.map(str::to_string);
    match format {
        TranscriptFormat::DiarizedJson => request.diarization = Some(true),
        format if format.needs_segments() => request.timestamps = Some("segment".to_string()),
        _ => {}
    }
    request.idempotency_key = call.idempotency_key.clone();
    let facts = RequestFacts {
        model: Some(&model),
        input_param: Some("file"),
    };
    let request = normalized(
        request,
        AudioSpeechRecognitionRequest::from_json,
        facts,
        call.now_ms,
    )?;
    let response = handler
        .handle_audio_speech_recognition(request.clone(), call.ctx.clone())
        .await
        .map_err(|error| rpc_error(&error, facts, call.now_ms))?;
    check_status(
        response.status,
        response.error.as_ref(),
        &response.task_id,
        facts,
        call.now_ms,
    )?;
    encode_transcription(&response, format, request.language.as_deref())
}

fn transcription_usage(usage: Option<&AiUsage>) -> Option<Value> {
    let usage = usage?;
    if usage.input_tokens.is_some() || usage.output_tokens.is_some() {
        let input = usage.input_tokens.unwrap_or(0);
        let output = usage.output_tokens.unwrap_or(0);
        let mut encoded = json!({
            "type": "tokens",
            "input_tokens": input,
            "output_tokens": output,
            "total_tokens": usage.total_tokens.unwrap_or(input.saturating_add(output)),
        });
        if let Some(audio) = usage.audio_input_tokens {
            encoded["input_token_details"] = json!({
                "audio_tokens": audio,
                "text_tokens": input.saturating_sub(audio),
            });
        }
        return Some(encoded);
    }
    usage
        .audio_seconds
        .map(|seconds| json!({"type": "duration", "seconds": seconds}))
}

fn timestamp(seconds: f64, separator: char) -> String {
    let millis = (seconds.max(0.0) * 1000.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02}{separator}{:03}",
        millis / 3_600_000,
        millis / 60_000 % 60,
        millis / 1000 % 60,
        millis % 1000
    )
}

fn encode_transcription(
    response: &AudioSpeechRecognitionResponse,
    format: TranscriptFormat,
    language: Option<&str>,
) -> Result<ServerReply, ServerError> {
    let text = response.text.clone().unwrap_or_else(|| {
        response
            .segments
            .iter()
            .map(|segment| segment.text.trim())
            .collect::<Vec<_>>()
            .join(" ")
    });
    if format.needs_segments() && response.segments.is_empty() && !text.trim().is_empty() {
        return Err(ServerError::bad_gateway(
            "unsupported_output",
            "The model returned no timestamped segments, which this response format needs.",
        ));
    }
    let diagnostic = response.diagnostic.as_ref();
    let duration = diagnostic
        .and_then(|diagnostic| diagnostic.get("duration"))
        .and_then(Value::as_f64)
        .or_else(|| {
            response
                .usage
                .as_ref()
                .and_then(|usage| usage.audio_seconds)
        })
        .or_else(|| response.segments.last().map(|segment| segment.end_seconds));
    let usage = transcription_usage(response.usage.as_ref());
    let with_usage = |mut body: Value| {
        if let Some(usage) = &usage {
            body["usage"] = usage.clone();
        }
        body
    };
    Ok(match format {
        TranscriptFormat::Json => ServerReply::ok(with_usage(json!({"text": text}))),
        TranscriptFormat::Text => {
            ServerReply::bytes("text/plain; charset=utf-8", text.into_bytes())
        }
        TranscriptFormat::VerboseJson => {
            let language = diagnostic
                .and_then(|diagnostic| diagnostic.get("language"))
                .and_then(Value::as_str)
                .or(language);
            let segments = response
                .segments
                .iter()
                .enumerate()
                .map(|(index, segment)| {
                    json!({
                        "id": index,
                        "start": segment.start_seconds,
                        "end": segment.end_seconds,
                        "text": segment.text,
                    })
                })
                .collect::<Vec<_>>();
            ServerReply::ok(with_usage(json!({
                "task": "transcribe",
                "language": language,
                "duration": duration,
                "text": text,
                "segments": segments,
            })))
        }
        TranscriptFormat::DiarizedJson => {
            let segments = response
                .segments
                .iter()
                .map(|segment| {
                    json!({
                        "type": "transcript.text.segment",
                        "id": segment.id,
                        "start": segment.start_seconds,
                        "end": segment.end_seconds,
                        "text": segment.text,
                        "speaker": segment.speaker,
                    })
                })
                .collect::<Vec<_>>();
            ServerReply::ok(with_usage(json!({
                "task": "transcribe",
                "duration": duration,
                "text": text,
                "segments": segments,
            })))
        }
        TranscriptFormat::Srt => {
            let mut out = String::new();
            for (index, segment) in response.segments.iter().enumerate() {
                out.push_str(&format!(
                    "{}\n{} --> {}\n{}\n\n",
                    index + 1,
                    timestamp(segment.start_seconds, ','),
                    timestamp(segment.end_seconds, ','),
                    segment.text.trim()
                ));
            }
            ServerReply::bytes("text/plain; charset=utf-8", out.into_bytes())
        }
        TranscriptFormat::Vtt => {
            let mut out = String::from("WEBVTT\n\n");
            for segment in &response.segments {
                out.push_str(&format!(
                    "{} --> {}\n{}\n\n",
                    timestamp(segment.start_seconds, '.'),
                    timestamp(segment.end_seconds, '.'),
                    segment.text.trim()
                ));
            }
            ServerReply::bytes("text/vtt; charset=utf-8", out.into_bytes())
        }
    })
}

#[cfg(test)]
#[path = "openai_media_tests.rs"]
mod tests;
