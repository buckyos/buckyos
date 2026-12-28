//! OpenAI family: Chat Completions, Models and Embeddings
//! (`https://<zone>/kapi/aicc/openai/v1`).
//!
//! Decoding is strict: every object level only takes the fields this file
//! names, a field AICC cannot carry is a 400 that names it, and a field is
//! accepted without a mapping only when its value changes nothing
//! ([`ParamKind::DefaultOnly`]) or it is an end-user identifier that never
//! reaches a Provider ([`ParamKind::Ignored`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use buckyos_api::{
    validate_exact_model_name, AiContent, AiMessage, AiMethodStatus, AiRole, AiToolResultContent,
    AiToolSpec, AiUsage, AiccError, AiccProviderView, AiccProviderViewModel, EmbeddingTextItem,
    EmbeddingTextRequest, EmbeddingTextResponse, LlmChatInvokeRequest, LlmChatInvokeResponse,
    LlmResponseFormat, ProviderStateCoordinate, ResourceRef,
};
use serde_json::{json, Map, Value};

use super::{aicc_error, serves, Family, RequestFacts, ServerError};

/// Provider-state namespace of OpenAI-family refusals, the same block the
/// Chat Completions client decodes a `refusal` into.
const OPENAI_STATE_NAMESPACE: &str = "openai";
const REFUSAL_STATE_TYPE: &str = "chat_completion_refusal";

/// `encoding_format` of an embeddings request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EncodingFormat {
    Float,
    /// Little-endian `f32` bytes, base64.
    Base64,
}

/// How a top-level request parameter is handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ParamKind {
    /// Mapped to an AICC request field.
    Mapped,
    /// Accepted only at a value that changes nothing.
    DefaultOnly,
    /// Accepted and not used: an end-user identifier, never sent to a
    /// Provider (§6 Q10).
    Ignored,
    /// Accepted only when absent or `null`.
    Refused,
}

/// One top-level parameter; the catalog table is generated from these.
pub(crate) struct ParamRule {
    pub name: &'static str,
    pub kind: ParamKind,
    /// What AICC does with it (document, Chinese; read by the catalog test).
    #[cfg_attr(not(test), allow(dead_code))]
    pub doc: &'static str,
    /// Why another value is refused (error message, English).
    pub reason: &'static str,
}

pub(super) const fn rule(
    name: &'static str,
    kind: ParamKind,
    doc: &'static str,
    reason: &'static str,
) -> ParamRule {
    ParamRule {
        name,
        kind,
        doc,
        reason,
    }
}

use ParamKind::{DefaultOnly, Ignored, Mapped, Refused};

pub(super) const NOT_STREAMING: &str = "AICC does not stream";

/// `POST /chat/completions`, checked against the OpenAI API reference
/// (openai-python `completion_create_params.py`, 2026-11).
pub(crate) const CHAT_COMPLETIONS_PARAMS: &[ParamRule] = &[
    rule("model", Mapped, "`exact_model`：只接受精确模型名，其它值 404", ""),
    rule("messages", Mapped, "`messages`，见下文", ""),
    rule("tools", Mapped, "`tools`：只接受 `function` 工具", ""),
    rule("response_format", Mapped, "`response_format`：`text`、`json_schema`；`json_object` 拒绝", ""),
    rule("temperature", Mapped, "`temperature`（0–2）", ""),
    rule("top_p", Mapped, "`top_p`（0–1）", ""),
    rule("max_completion_tokens", Mapped, "`max_output_tokens`", ""),
    rule("max_tokens", Mapped, "`max_output_tokens`；与 `max_completion_tokens` 同时出现时必须相等", ""),
    rule("stop", Mapped, "`stop`：字符串或字符串数组，不能有空串", ""),
    rule("seed", Mapped, "`seed`：只接受非负整数", ""),
    rule("web_search_options", Mapped, "`web_search = true`；子字段只接受 `search_context_size = medium`", ""),
    rule("stream", DefaultOnly, "`false`：AICC 不支持流式", NOT_STREAMING),
    rule("tool_choice", DefaultOnly, "`auto`；没有 `tools` 时也接受 `none`", "AICC lets the model decide whether to call a tool; only `auto` is accepted (or `none` without tools)"),
    rule("parallel_tool_calls", DefaultOnly, "`true`", "AICC cannot restrict the model to one tool call; only `true` is accepted"),
    rule("n", DefaultOnly, "`1`", "AICC returns one choice; only `1` is accepted"),
    rule("presence_penalty", DefaultOnly, "`0`", "AICC does not map penalties; only `0` is accepted"),
    rule("frequency_penalty", DefaultOnly, "`0`", "AICC does not map penalties; only `0` is accepted"),
    rule("logit_bias", DefaultOnly, "`{}`", "AICC does not map logit bias; only an empty object is accepted"),
    rule("logprobs", DefaultOnly, "`false`", "AICC does not return log probabilities; only `false` is accepted"),
    rule("modalities", DefaultOnly, "`[\"text\"]`", "AICC Chat Completions returns text; only [\"text\"] is accepted"),
    rule("service_tier", DefaultOnly, "`auto`", "the service tier is the upstream Provider's setting; only `auto` is accepted"),
    rule("store", DefaultOnly, "`false`", "AICC does not store completions; only `false` is accepted"),
    rule("metadata", DefaultOnly, "`{}`：只用于 `store`", "metadata is only kept with `store`, which AICC does not support; only an empty object is accepted"),
    rule("user", Ignored, "最终用户标识，不传给 Provider", ""),
    rule("safety_identifier", Ignored, "最终用户标识，不传给 Provider", ""),
    rule("stream_options", Refused, "只用于流式", NOT_STREAMING),
    rule("top_logprobs", Refused, "AICC 不返回 logprobs", "AICC does not return log probabilities"),
    rule("reasoning_effort", Refused, "推理档位由精确模型的 variant 表达，例如 `gpt-5.1:reasoning-high@<实例>`", "the reasoning effort is part of the exact model: choose its reasoning variant (for example `gpt-5.1:reasoning-high@<instance>`) from /models"),
    rule("verbosity", Refused, "AICC 没有这个字段", "AICC does not map verbosity"),
    rule("audio", Refused, "不支持音频输出", "AICC Chat Completions does not return audio"),
    rule("prediction", Refused, "AICC 没有这个字段", "AICC does not map predicted outputs"),
    rule("prompt_cache_key", Refused, "缓存由 Provider 自己决定", "AICC does not map prompt cache keys"),
    rule("prompt_cache_options", Refused, "缓存由 Provider 自己决定", "AICC does not map prompt cache options"),
    rule("prompt_cache_retention", Refused, "缓存由 Provider 自己决定", "AICC does not map prompt cache retention"),
    rule("moderation", Refused, "AICC 没有这个字段", "AICC does not map moderation"),
    rule("functions", Refused, "已废弃，用 `tools`", "`functions` is deprecated; use `tools`"),
    rule("function_call", Refused, "已废弃，用 `tool_choice`", "`function_call` is deprecated; use `tool_choice`"),
];

/// `POST /embeddings`.
pub(crate) const EMBEDDINGS_PARAMS: &[ParamRule] = &[
    rule(
        "model",
        Mapped,
        "`exact_model`：只接受精确模型名，其它值 404",
        "",
    ),
    rule(
        "input",
        Mapped,
        "`items`：字符串或字符串数组，不能有空串；token 数组拒绝",
        "",
    ),
    rule("dimensions", Mapped, "`dimensions`", ""),
    rule(
        "encoding_format",
        Mapped,
        "`float`（缺省）或 `base64`（小端 `f32`）；结果总是内联返回（`prefer_artifact = false`）",
        "",
    ),
    rule("user", Ignored, "最终用户标识，不传给 Provider", ""),
];

/// AICC `finish_reason` (Provider-native, compared case-insensitively) →
/// OpenAI. Anything else is `stop`. A `stop` with tool calls is `tool_calls`;
/// `tool_calls` without one (server-side tools) is `stop`.
pub(crate) const FINISH_REASONS: &[(&str, &str)] = &[
    ("stop", "stop"),
    ("end_turn", "stop"),
    ("stop_sequence", "stop"),
    ("completed", "stop"),
    ("length", "length"),
    ("max_tokens", "length"),
    ("max_output_tokens", "length"),
    ("model_context_window_exceeded", "length"),
    ("tool_calls", "tool_calls"),
    ("tool_use", "tool_calls"),
    ("function_call", "tool_calls"),
    ("content_filter", "content_filter"),
    ("refusal", "content_filter"),
    ("safety", "content_filter"),
    ("recitation", "content_filter"),
    ("blocklist", "content_filter"),
    ("prohibited_content", "content_filter"),
    ("spii", "content_filter"),
    ("image_safety", "content_filter"),
];

// ---------------------------------------------------------------------------
// JSON helpers. `null` is the same as absent everywhere (OpenAI semantics).

pub(super) fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

pub(super) fn index(path: &str, position: usize) -> String {
    format!("{path}[{position}]")
}

pub(super) fn parse_object(body: &[u8]) -> Result<Map<String, Value>, ServerError> {
    let value: Value = serde_json::from_slice(body).map_err(|error| {
        ServerError::invalid_body(format!(
            "We could not parse the JSON body of your request: {error}"
        ))
    })?;
    match value {
        Value::Object(map) => Ok(map),
        _ => Err(ServerError::invalid_body(
            "The request body must be a JSON object.",
        )),
    }
}

pub(super) fn get<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    map.get(key).filter(|value| !value.is_null())
}

pub(super) fn check_keys(
    map: &Map<String, Value>,
    allowed: &[&str],
    path: &str,
) -> Result<(), ServerError> {
    for key in map.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(ServerError::unknown_parameter(&join(path, key)));
        }
    }
    Ok(())
}

pub(super) fn as_object<'a>(
    value: &'a Value,
    path: &str,
) -> Result<&'a Map<String, Value>, ServerError> {
    value
        .as_object()
        .ok_or_else(|| ServerError::invalid_type(path, "an object"))
}

pub(super) fn as_str<'a>(value: &'a Value, path: &str) -> Result<&'a str, ServerError> {
    value
        .as_str()
        .ok_or_else(|| ServerError::invalid_type(path, "a string"))
}

pub(super) fn opt_str<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<Option<&'a str>, ServerError> {
    get(map, key)
        .map(|value| as_str(value, &join(path, key)))
        .transpose()
}

pub(super) fn req<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<&'a Value, ServerError> {
    get(map, key).ok_or_else(|| ServerError::missing_parameter(&join(path, key)))
}

pub(super) fn req_str<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<&'a str, ServerError> {
    as_str(req(map, key, path)?, &join(path, key))
}

pub(super) fn opt_bool(map: &Map<String, Value>, key: &str) -> Result<Option<bool>, ServerError> {
    get(map, key)
        .map(|value| {
            value
                .as_bool()
                .ok_or_else(|| ServerError::invalid_type(key, "a boolean"))
        })
        .transpose()
}

pub(super) fn opt_number(map: &Map<String, Value>, key: &str) -> Result<Option<f64>, ServerError> {
    get(map, key)
        .map(|value| {
            value
                .as_f64()
                .filter(|number| number.is_finite())
                .ok_or_else(|| ServerError::invalid_type(key, "a number"))
        })
        .transpose()
}

pub(super) fn opt_number_in(
    map: &Map<String, Value>,
    key: &str,
    min: f64,
    max: f64,
) -> Result<Option<f64>, ServerError> {
    let number = opt_number(map, key)?;
    if let Some(number) = number {
        if !(min..=max).contains(&number) {
            return Err(ServerError::invalid_value(
                key,
                format!("{number} is outside {min} to {max}."),
            ));
        }
    }
    Ok(number)
}

pub(super) fn opt_positive_integer(
    map: &Map<String, Value>,
    key: &str,
) -> Result<Option<u64>, ServerError> {
    let Some(value) = get(map, key) else {
        return Ok(None);
    };
    let number = value
        .as_u64()
        .or_else(|| value.as_i64().map(|_| 0))
        .ok_or_else(|| ServerError::invalid_type(key, "an integer"))?;
    if number == 0 {
        return Err(ServerError::invalid_value(key, "must be at least 1."));
    }
    Ok(Some(number))
}

pub(super) fn rule_for<'a>(rules: &'a [ParamRule], name: &str) -> &'a ParamRule {
    rules
        .iter()
        .find(|rule| rule.name == name)
        .unwrap_or_else(|| panic!("{name} has no parameter rule"))
}

pub(super) fn not_default(rules: &[ParamRule], name: &str) -> ServerError {
    ServerError::unsupported_value(name, rule_for(rules, name).reason)
}

/// Unknown parameters and refused parameters with a value.
pub(super) fn check_params(
    body: &Map<String, Value>,
    rules: &[ParamRule],
) -> Result<(), ServerError> {
    for (key, value) in body {
        let Some(rule) = rules.iter().find(|rule| rule.name == key) else {
            return Err(ServerError::unknown_parameter(key));
        };
        if rule.kind == Refused && !value.is_null() {
            return Err(ServerError::unsupported_parameter(key, rule.reason));
        }
        if rule.kind == Ignored && !value.is_null() && !value.is_string() {
            return Err(ServerError::invalid_type(key, "a string"));
        }
    }
    Ok(())
}

/// Exact model names only; a usecase or a malformed name gets the same
/// answer as a model that is not permitted.
pub(super) fn decode_model(body: &Map<String, Value>) -> Result<String, ServerError> {
    let model = req_str(body, "model", "")?;
    if validate_exact_model_name(model).is_err()
        || crate::model::ExactModelName::parse(model).is_err()
    {
        return Err(ServerError::model_not_found(model));
    }
    Ok(model.to_string())
}

// ---------------------------------------------------------------------------
// Chat Completions request.

pub(crate) fn decode_chat_completions(body: &[u8]) -> Result<LlmChatInvokeRequest, ServerError> {
    let rules = CHAT_COMPLETIONS_PARAMS;
    let body = parse_object(body)?;
    let model = decode_model(&body)?;
    check_params(&body, rules)?;
    if opt_bool(&body, "stream")? == Some(true) {
        return Err(ServerError::stream_not_supported());
    }

    let messages = decode_messages(&body)?;
    let tools = decode_tools(&body)?;
    decode_tool_choice(&body, !tools.is_empty())?;
    if opt_bool(&body, "parallel_tool_calls")? == Some(false) {
        return Err(not_default(rules, "parallel_tool_calls"));
    }
    if let Some(n) = opt_positive_integer(&body, "n")? {
        if n != 1 {
            return Err(not_default(rules, "n"));
        }
    }
    for penalty in ["presence_penalty", "frequency_penalty"] {
        if opt_number(&body, penalty)?.is_some_and(|value| value != 0.0) {
            return Err(not_default(rules, penalty));
        }
    }
    for key in ["logit_bias", "metadata"] {
        if let Some(value) = get(&body, key) {
            if !as_object(value, key)?.is_empty() {
                return Err(not_default(rules, key));
            }
        }
    }
    for key in ["logprobs", "store"] {
        if opt_bool(&body, key)? == Some(true) {
            return Err(not_default(rules, key));
        }
    }
    if let Some(modalities) = get(&body, "modalities") {
        let modalities = modalities
            .as_array()
            .ok_or_else(|| ServerError::invalid_type("modalities", "an array"))?;
        if modalities.len() != 1 || modalities[0].as_str() != Some("text") {
            return Err(not_default(rules, "modalities"));
        }
    }
    if let Some(tier) = opt_str(&body, "service_tier", "")? {
        if tier != "auto" {
            return Err(not_default(rules, "service_tier"));
        }
    }

    let mut request = LlmChatInvokeRequest::new(model, messages);
    request.tools = tools;
    request.response_format = decode_response_format(&body)?;
    request.temperature = opt_number_in(&body, "temperature", 0.0, 2.0)?;
    request.top_p = opt_number_in(&body, "top_p", 0.0, 1.0)?;
    request.max_output_tokens = decode_max_tokens(&body)?;
    request.stop = decode_stop(&body)?;
    request.seed = decode_seed(&body)?;
    request.web_search = decode_web_search(&body)?;
    Ok(request)
}

fn decode_messages(body: &Map<String, Value>) -> Result<Vec<AiMessage>, ServerError> {
    let messages = req(body, "messages", "")?
        .as_array()
        .ok_or_else(|| ServerError::invalid_type("messages", "an array"))?;
    if messages.is_empty() {
        return Err(ServerError::invalid_value(
            "messages",
            "at least one message is required.",
        ));
    }
    messages
        .iter()
        .enumerate()
        .map(|(position, message)| decode_message(message, &index("messages", position)))
        .collect()
}

pub(super) fn refuse_present(
    map: &Map<String, Value>,
    key: &str,
    path: &str,
    reason: &str,
) -> Result<(), ServerError> {
    if get(map, key).is_some() {
        return Err(ServerError::unsupported_parameter(&join(path, key), reason));
    }
    Ok(())
}

const NAME_REASON: &str = "AICC messages carry no participant name";

fn decode_message(value: &Value, path: &str) -> Result<AiMessage, ServerError> {
    let map = as_object(value, path)?;
    let role = req_str(map, "role", path)?;
    let message = match role {
        "system" | "developer" => {
            check_keys(map, &["role", "content", "name"], path)?;
            refuse_present(map, "name", path, NAME_REASON)?;
            let content = decode_text_parts(req(map, "content", path)?, &join(path, "content"))?
                .into_iter()
                .map(|text| AiContent::Text { text })
                .collect();
            let role = if role == "system" {
                AiRole::System
            } else {
                AiRole::Developer
            };
            AiMessage::new(role, content)
        }
        "user" => {
            check_keys(map, &["role", "content", "name"], path)?;
            refuse_present(map, "name", path, NAME_REASON)?;
            AiMessage::new(
                AiRole::User,
                decode_user_content(req(map, "content", path)?, &join(path, "content"))?,
            )
        }
        "assistant" => decode_assistant_message(map, path)?,
        "tool" => {
            check_keys(map, &["role", "content", "tool_call_id"], path)?;
            let call_id = req_str(map, "tool_call_id", path)?;
            if call_id.trim().is_empty() {
                return Err(ServerError::invalid_value(
                    &join(path, "tool_call_id"),
                    "must not be empty.",
                ));
            }
            let content = decode_text_parts(req(map, "content", path)?, &join(path, "content"))?
                .into_iter()
                .map(AiToolResultContent::text)
                .collect();
            AiMessage::new(
                AiRole::Tool,
                vec![AiContent::ToolResult {
                    call_id: call_id.to_string(),
                    content,
                    is_error: false,
                }],
            )
        }
        "function" => {
            return Err(ServerError::unsupported_value(
                &join(path, "role"),
                "the `function` role is deprecated; use `tool`.",
            ))
        }
        other => {
            return Err(ServerError::invalid_value(
                &join(path, "role"),
                format!("`{other}` is not a message role."),
            ))
        }
    };
    message
        .validate()
        .map_err(|error| ServerError::invalid_value(path, format!("{error}.")))?;
    Ok(message)
}

/// A string or an array of `text` parts (system, developer, tool).
pub(super) fn decode_text_parts(value: &Value, path: &str) -> Result<Vec<String>, ServerError> {
    match value {
        Value::String(text) => Ok(vec![text.clone()]),
        Value::Array(parts) => {
            if parts.is_empty() {
                return Err(ServerError::invalid_value(
                    path,
                    "must not be an empty array.",
                ));
            }
            parts
                .iter()
                .enumerate()
                .map(|(position, part)| {
                    let part_path = index(path, position);
                    let part = as_object(part, &part_path)?;
                    let kind = req_str(part, "type", &part_path)?;
                    if kind != "text" {
                        return Err(ServerError::unsupported_value(
                            &join(&part_path, "type"),
                            format!("this message only takes `text` parts, not `{kind}`."),
                        ));
                    }
                    check_keys(part, &["type", "text"], &part_path)?;
                    Ok(req_str(part, "text", &part_path)?.to_string())
                })
                .collect()
        }
        _ => Err(ServerError::invalid_type(
            path,
            "a string or an array of content parts",
        )),
    }
}

fn decode_user_content(value: &Value, path: &str) -> Result<Vec<AiContent>, ServerError> {
    let parts = match value {
        Value::String(text) => return Ok(vec![AiContent::text(text.clone())]),
        Value::Array(parts) => parts,
        _ => {
            return Err(ServerError::invalid_type(
                path,
                "a string or an array of content parts",
            ))
        }
    };
    if parts.is_empty() {
        return Err(ServerError::invalid_value(
            path,
            "must not be an empty array.",
        ));
    }
    parts
        .iter()
        .enumerate()
        .map(|(position, part)| {
            let part_path = index(path, position);
            let part = as_object(part, &part_path)?;
            match req_str(part, "type", &part_path)? {
                "text" => {
                    check_keys(part, &["type", "text"], &part_path)?;
                    Ok(AiContent::text(req_str(part, "text", &part_path)?))
                }
                "image_url" => {
                    check_keys(part, &["type", "image_url"], &part_path)?;
                    decode_image_url(
                        req(part, "image_url", &part_path)?,
                        &join(&part_path, "image_url"),
                    )
                }
                "file" => {
                    check_keys(part, &["type", "file"], &part_path)?;
                    decode_file(req(part, "file", &part_path)?, &join(&part_path, "file"))
                }
                "input_audio" => Err(ServerError::unsupported_value(
                    &join(&part_path, "type"),
                    "AICC Chat Completions does not take audio input.",
                )),
                other => Err(ServerError::invalid_value(
                    &join(&part_path, "type"),
                    format!("`{other}` is not a content part type."),
                )),
            }
        })
        .collect()
}

/// `{url, detail?}` (or a bare URL string). A data URL is inlined; an
/// http(s) URL is fetched under AICC's resource rules.
fn decode_image_url(value: &Value, path: &str) -> Result<AiContent, ServerError> {
    let (url, url_path) = match value {
        Value::String(url) => (url.as_str(), path.to_string()),
        Value::Object(map) => {
            check_keys(map, &["url", "detail"], path)?;
            if let Some(detail) = opt_str(map, "detail", path)? {
                match detail {
                    "auto" => {}
                    "low" | "high" | "original" => {
                        return Err(ServerError::unsupported_value(
                            &join(path, "detail"),
                            format!(
                                "AICC sends images at the model's default detail; omit `detail` or use `auto`, not `{detail}`."
                            ),
                        ))
                    }
                    other => {
                        return Err(ServerError::invalid_value(
                            &join(path, "detail"),
                            format!("`{other}` is not an image detail."),
                        ))
                    }
                }
            }
            (req_str(map, "url", path)?, join(path, "url"))
        }
        _ => return Err(ServerError::invalid_type(path, "an object")),
    };
    if let Some((mime, data)) = parse_data_url(url, &url_path)? {
        if !mime.starts_with("image/") {
            return Err(ServerError::invalid_value(
                &url_path,
                format!("an image data URL must have an image MIME type, not `{mime}`."),
            ));
        }
        return Ok(AiContent::image(ResourceRef::base64(mime, data)));
    }
    let parsed = reqwest::Url::parse(url).map_err(|_| {
        ServerError::invalid_value(&url_path, "must be an http(s) URL or a data URL.")
    })?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(ServerError::invalid_value(
            &url_path,
            "must be an http(s) URL or a data URL.",
        ));
    }
    Ok(AiContent::image(ResourceRef::url(url.to_string(), None)))
}

/// `{file_data, filename?}`: a data URL, mapped to a document.
fn decode_file(value: &Value, path: &str) -> Result<AiContent, ServerError> {
    let map = as_object(value, path)?;
    check_keys(map, &["file_data", "file_id", "filename"], path)?;
    refuse_present(
        map,
        "file_id",
        path,
        "AICC has no Files API; send the file inline as `file_data`",
    )?;
    let data_path = join(path, "file_data");
    let data_url = req_str(map, "file_data", path)?;
    let (mime, data) = parse_data_url(data_url, &data_path)?.ok_or_else(|| {
        ServerError::invalid_value(
            &data_path,
            "must be a data URL (data:<mime>;base64,<data>).",
        )
    })?;
    Ok(AiContent::Document {
        source: ResourceRef::base64(mime, data),
        title: opt_str(map, "filename", path)?.map(str::to_string),
    })
}

/// `data:<mime>[;params];base64,<data>` → `(mime, data)`; `None` when the
/// value is not a data URL.
pub(super) fn parse_data_url(
    url: &str,
    path: &str,
) -> Result<Option<(String, String)>, ServerError> {
    if !url
        .get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"))
    {
        return Ok(None);
    }
    let invalid = || {
        ServerError::invalid_value(
            path,
            "must be a base64 data URL (data:<mime>;base64,<data>).",
        )
    };
    let (meta, data) = url[5..].split_once(',').ok_or_else(invalid)?;
    let (media, encoding) = meta.rsplit_once(';').ok_or_else(invalid)?;
    if !encoding.eq_ignore_ascii_case("base64") {
        return Err(invalid());
    }
    let mime = media
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if data.is_empty() || !mime.contains('/') || STANDARD.decode(data).is_err() {
        return Err(invalid());
    }
    Ok(Some((mime, data.to_string())))
}

fn refusal_block(refusal: &str) -> AiContent {
    AiContent::ProviderState {
        source: ProviderStateCoordinate::unbound(),
        provider: OPENAI_STATE_NAMESPACE.to_string(),
        value: json!({"type": REFUSAL_STATE_TYPE, "refusal": refusal}),
    }
}

fn decode_assistant_message(
    map: &Map<String, Value>,
    path: &str,
) -> Result<AiMessage, ServerError> {
    check_keys(
        map,
        &[
            "role",
            "content",
            "name",
            "refusal",
            "tool_calls",
            "audio",
            "function_call",
        ],
        path,
    )?;
    refuse_present(map, "name", path, NAME_REASON)?;
    refuse_present(
        map,
        "audio",
        path,
        "AICC Chat Completions does not return audio",
    )?;
    refuse_present(
        map,
        "function_call",
        path,
        "`function_call` is deprecated; use `tool_calls`",
    )?;
    let mut content = Vec::new();
    let content_path = join(path, "content");
    match get(map, "content") {
        None => {}
        Some(Value::String(text)) => content.push(AiContent::text(text.clone())),
        Some(Value::Array(parts)) => {
            for (position, part) in parts.iter().enumerate() {
                let part_path = index(&content_path, position);
                let part = as_object(part, &part_path)?;
                match req_str(part, "type", &part_path)? {
                    "text" => {
                        check_keys(part, &["type", "text"], &part_path)?;
                        content.push(AiContent::text(req_str(part, "text", &part_path)?));
                    }
                    "refusal" => {
                        check_keys(part, &["type", "refusal"], &part_path)?;
                        content.push(refusal_block(req_str(part, "refusal", &part_path)?));
                    }
                    other => {
                        return Err(ServerError::unsupported_value(
                            &join(&part_path, "type"),
                            format!("assistant content only takes `text` and `refusal` parts, not `{other}`."),
                        ))
                    }
                }
            }
        }
        Some(_) => {
            return Err(ServerError::invalid_type(
                &content_path,
                "a string, an array of content parts or null",
            ))
        }
    }
    if let Some(refusal) = opt_str(map, "refusal", path)? {
        content.push(refusal_block(refusal));
    }
    if let Some(calls) = get(map, "tool_calls") {
        let calls_path = join(path, "tool_calls");
        let calls = calls
            .as_array()
            .ok_or_else(|| ServerError::invalid_type(&calls_path, "an array"))?;
        for (position, call) in calls.iter().enumerate() {
            content.push(decode_tool_call(call, &index(&calls_path, position))?);
        }
    }
    if content.is_empty() {
        return Err(ServerError::invalid_value(
            path,
            "an assistant message needs `content` or `tool_calls`.",
        ));
    }
    Ok(AiMessage::new(AiRole::Assistant, content))
}

fn decode_tool_call(value: &Value, path: &str) -> Result<AiContent, ServerError> {
    let map = as_object(value, path)?;
    check_keys(map, &["id", "type", "function", "custom"], path)?;
    match req_str(map, "type", path)? {
        "function" => {}
        "custom" => {
            return Err(ServerError::unsupported_value(
                &join(path, "type"),
                "AICC only takes function tools.",
            ))
        }
        other => {
            return Err(ServerError::invalid_value(
                &join(path, "type"),
                format!("`{other}` is not a tool call type."),
            ))
        }
    }
    refuse_present(map, "custom", path, "AICC only takes function tools")?;
    let call_id = req_str(map, "id", path)?;
    if call_id.trim().is_empty() {
        return Err(ServerError::invalid_value(
            &join(path, "id"),
            "must not be empty.",
        ));
    }
    let function_path = join(path, "function");
    let function = as_object(req(map, "function", path)?, &function_path)?;
    check_keys(function, &["name", "arguments"], &function_path)?;
    let name = req_str(function, "name", &function_path)?;
    let arguments_path = join(&function_path, "arguments");
    let arguments = req_str(function, "arguments", &function_path)?;
    let args: HashMap<String, Value> = if arguments.trim().is_empty() {
        HashMap::new()
    } else {
        match serde_json::from_str::<Value>(arguments) {
            Ok(Value::Object(object)) => object.into_iter().collect(),
            _ => {
                return Err(ServerError::invalid_value(
                    &arguments_path,
                    "must be a JSON object encoded as a string.",
                ))
            }
        }
    };
    Ok(AiContent::ToolUse {
        call_id: call_id.to_string(),
        name: name.to_string(),
        args,
    })
}

pub(super) fn decode_tools(body: &Map<String, Value>) -> Result<Vec<AiToolSpec>, ServerError> {
    let Some(tools) = get(body, "tools") else {
        return Ok(Vec::new());
    };
    let tools = tools
        .as_array()
        .ok_or_else(|| ServerError::invalid_type("tools", "an array"))?;
    tools
        .iter()
        .enumerate()
        .map(|(position, tool)| {
            let path = index("tools", position);
            let map = as_object(tool, &path)?;
            check_keys(map, &["type", "function", "custom"], &path)?;
            match req_str(map, "type", &path)? {
                "function" => {}
                "custom" => {
                    return Err(ServerError::unsupported_value(
                        &join(&path, "type"),
                        "AICC only takes function tools.",
                    ))
                }
                other => {
                    return Err(ServerError::invalid_value(
                        &join(&path, "type"),
                        format!("`{other}` is not a tool type."),
                    ))
                }
            }
            refuse_present(map, "custom", &path, "AICC only takes function tools")?;
            let function_path = join(&path, "function");
            let function = as_object(req(map, "function", &path)?, &function_path)?;
            check_keys(
                function,
                &["name", "description", "parameters", "strict"],
                &function_path,
            )?;
            let name = req_str(function, "name", &function_path)?;
            if name.trim().is_empty() {
                return Err(ServerError::invalid_value(
                    &join(&function_path, "name"),
                    "must not be empty.",
                ));
            }
            if function.get("strict").and_then(Value::as_bool) == Some(true) {
                return Err(ServerError::unsupported_value(
                    &join(&function_path, "strict"),
                    "AICC does not map strict function calling; omit `strict` or set it to false.",
                ));
            }
            if let Some(strict) = get(function, "strict") {
                if !strict.is_boolean() {
                    return Err(ServerError::invalid_type(
                        &join(&function_path, "strict"),
                        "a boolean",
                    ));
                }
            }
            let parameters = match get(function, "parameters") {
                // "Omitting parameters defines a function with an empty parameter list."
                None => json!({"type": "object", "properties": {}}),
                Some(Value::Object(schema)) => Value::Object(schema.clone()),
                Some(_) => {
                    return Err(ServerError::invalid_type(
                        &join(&function_path, "parameters"),
                        "a JSON Schema object",
                    ))
                }
            };
            Ok(AiToolSpec {
                tool_type: "function".to_string(),
                name: name.to_string(),
                description: opt_str(function, "description", &function_path)?
                    .unwrap_or_default()
                    .to_string(),
                args_json_schema: parameters,
                output_schema: None,
            })
        })
        .collect()
}

fn decode_tool_choice(body: &Map<String, Value>, has_tools: bool) -> Result<(), ServerError> {
    match get(body, "tool_choice") {
        None => Ok(()),
        Some(Value::String(choice)) => match choice.as_str() {
            "auto" => Ok(()),
            "none" if !has_tools => Ok(()),
            "none" | "required" => Err(not_default(CHAT_COMPLETIONS_PARAMS, "tool_choice")),
            other => Err(ServerError::invalid_value(
                "tool_choice",
                format!("`{other}` is not a tool choice."),
            )),
        },
        Some(Value::Object(_)) => Err(not_default(CHAT_COMPLETIONS_PARAMS, "tool_choice")),
        Some(_) => Err(ServerError::invalid_type(
            "tool_choice",
            "a string or an object",
        )),
    }
}

pub(super) fn decode_response_format(
    body: &Map<String, Value>,
) -> Result<Option<LlmResponseFormat>, ServerError> {
    const PATH: &str = "response_format";
    let Some(value) = get(body, PATH) else {
        return Ok(None);
    };
    let map = as_object(value, PATH)?;
    match req_str(map, "type", PATH)? {
        "text" => {
            check_keys(map, &["type"], PATH)?;
            Ok(Some(LlmResponseFormat::text()))
        }
        "json_schema" => {
            check_keys(map, &["type", "json_schema"], PATH)?;
            let schema_path = join(PATH, "json_schema");
            let schema = as_object(req(map, "json_schema", PATH)?, &schema_path)?;
            check_keys(
                schema,
                &["name", "description", "schema", "strict"],
                &schema_path,
            )?;
            refuse_present(
                schema,
                "description",
                &schema_path,
                "AICC response formats carry no description; describe the format in a message",
            )?;
            let name = req_str(schema, "name", &schema_path)?;
            if name.trim().is_empty() {
                return Err(ServerError::invalid_value(
                    &join(&schema_path, "name"),
                    "must not be empty.",
                ));
            }
            let body = req(schema, "schema", &schema_path)?;
            if !body.is_object() {
                return Err(ServerError::invalid_type(
                    &join(&schema_path, "schema"),
                    "a JSON Schema object",
                ));
            }
            let strict = get(schema, "strict")
                .map(|strict| {
                    strict.as_bool().ok_or_else(|| {
                        ServerError::invalid_type(&join(&schema_path, "strict"), "a boolean")
                    })
                })
                .transpose()?;
            Ok(Some(LlmResponseFormat::json_schema(
                Some(name.to_string()),
                body.clone(),
                strict,
            )))
        }
        "json_object" => Err(ServerError::unsupported_value(
            &join(PATH, "type"),
            "AICC does not support JSON mode (`json_object`); use `json_schema`.",
        )),
        other => Err(ServerError::invalid_value(
            &join(PATH, "type"),
            format!("`{other}` is not a response format."),
        )),
    }
}

fn decode_max_tokens(body: &Map<String, Value>) -> Result<Option<u64>, ServerError> {
    let completion = opt_positive_integer(body, "max_completion_tokens")?;
    let legacy = opt_positive_integer(body, "max_tokens")?;
    match (completion, legacy) {
        (Some(completion), Some(legacy)) if completion != legacy => {
            Err(ServerError::invalid_value(
                "max_tokens",
                "differs from max_completion_tokens; send only one of them.",
            ))
        }
        (completion, legacy) => Ok(completion.or(legacy)),
    }
}

fn decode_stop(body: &Map<String, Value>) -> Result<Vec<String>, ServerError> {
    let stops = match get(body, "stop") {
        None => return Ok(Vec::new()),
        Some(Value::String(stop)) => vec![(stop.as_str(), "stop".to_string())],
        Some(Value::Array(stops)) => stops
            .iter()
            .enumerate()
            .map(|(position, stop)| {
                let path = index("stop", position);
                as_str(stop, &path).map(|stop| (stop, path))
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => {
            return Err(ServerError::invalid_type(
                "stop",
                "a string or an array of strings",
            ))
        }
    };
    stops
        .into_iter()
        .map(|(stop, path)| {
            if stop.is_empty() {
                Err(ServerError::invalid_value(&path, "must not be empty."))
            } else {
                Ok(stop.to_string())
            }
        })
        .collect()
}

fn decode_seed(body: &Map<String, Value>) -> Result<Option<u64>, ServerError> {
    let Some(value) = get(body, "seed") else {
        return Ok(None);
    };
    if let Some(seed) = value.as_u64() {
        return Ok(Some(seed));
    }
    if value.as_i64().is_some() {
        return Err(ServerError::unsupported_value(
            "seed",
            "AICC takes a non-negative seed.",
        ));
    }
    Err(ServerError::invalid_type("seed", "an integer"))
}

fn decode_web_search(body: &Map<String, Value>) -> Result<bool, ServerError> {
    const PATH: &str = "web_search_options";
    let Some(value) = get(body, PATH) else {
        return Ok(false);
    };
    let map = as_object(value, PATH)?;
    check_keys(map, &["search_context_size", "user_location"], PATH)?;
    if let Some(size) = opt_str(map, "search_context_size", PATH)? {
        if size != "medium" {
            return Err(ServerError::unsupported_value(
                &join(PATH, "search_context_size"),
                "AICC searches with the model's default context size; only `medium` is accepted.",
            ));
        }
    }
    refuse_present(
        map,
        "user_location",
        PATH,
        "AICC does not map a search location",
    )?;
    Ok(true)
}

// ---------------------------------------------------------------------------
// Responses.

pub(super) fn check_status(
    status: AiMethodStatus,
    error: Option<&AiccError>,
    task_id: &str,
    facts: RequestFacts<'_>,
    now_ms: u64,
) -> Result<(), ServerError> {
    match status {
        AiMethodStatus::Succeeded => Ok(()),
        AiMethodStatus::Failed => Err(match error {
            Some(error) => aicc_error(error, facts, now_ms),
            None => ServerError::bad_gateway(
                "provider_error",
                format!("AICC task {task_id} failed without an error."),
            ),
        }),
        AiMethodStatus::Running => Err(ServerError::bad_gateway(
            "unexpected_running",
            format!("AICC returned the running task {task_id} for an immediate call."),
        )),
    }
}

/// OpenAI `finish_reason` for an AICC one.
pub(crate) fn finish_reason(aicc: Option<&str>, has_tool_calls: bool) -> &'static str {
    let mapped = aicc
        .and_then(|reason| {
            FINISH_REASONS
                .iter()
                .find(|(from, _)| from.eq_ignore_ascii_case(reason))
                .map(|(_, to)| *to)
        })
        .unwrap_or("stop");
    match (mapped, has_tool_calls) {
        ("stop", true) => "tool_calls",
        ("tool_calls", false) => "stop",
        (mapped, _) => mapped,
    }
}

pub(super) fn encode_tool_call(call_id: &str, name: &str, args: &HashMap<String, Value>) -> Value {
    // Sorted, so the same call always encodes the same way.
    let args = args.iter().collect::<BTreeMap<_, _>>();
    json!({
        "id": call_id,
        "type": "function",
        "function": {
            "name": name,
            "arguments": serde_json::to_string(&args).unwrap_or_else(|_| "{}".to_string()),
        }
    })
}

fn encode_chat_usage(usage: &AiUsage) -> Value {
    let prompt = usage.input_tokens.unwrap_or(0);
    let completion = usage.output_tokens.unwrap_or(0);
    let mut value = json!({
        "prompt_tokens": prompt,
        "completion_tokens": completion,
        "total_tokens": usage.total_tokens.unwrap_or(prompt.saturating_add(completion)),
    });
    let mut prompt_details = Map::new();
    if let Some(cached) = usage.cache_read_input_tokens {
        prompt_details.insert("cached_tokens".to_string(), json!(cached));
    }
    if let Some(audio) = usage.audio_input_tokens {
        prompt_details.insert("audio_tokens".to_string(), json!(audio));
    }
    if !prompt_details.is_empty() {
        value["prompt_tokens_details"] = Value::Object(prompt_details);
    }
    let mut completion_details = Map::new();
    if let Some(reasoning) = usage.reasoning_tokens {
        completion_details.insert("reasoning_tokens".to_string(), json!(reasoning));
    }
    if let Some(audio) = usage.audio_output_tokens {
        completion_details.insert("audio_tokens".to_string(), json!(audio));
    }
    if !completion_details.is_empty() {
        value["completion_tokens_details"] = Value::Object(completion_details);
    }
    value
}

/// A `chat.completion`. Thinking and other Provider state have no place in
/// Chat Completions and are not returned (OpenAI does not return reasoning
/// either); a refusal block becomes `message.refusal`. Media output is an
/// error: the first batch does not return images.
pub(crate) fn encode_chat_completions(
    model: &str,
    response: &LlmChatInvokeResponse,
    now_ms: u64,
) -> Result<Value, ServerError> {
    let facts = RequestFacts {
        model: Some(model),
        input_param: Some("messages"),
    };
    check_status(
        response.status,
        response.error.as_ref(),
        &response.task_id,
        facts,
        now_ms,
    )?;
    let mut text = String::new();
    let mut refusal: Option<String> = None;
    let mut tool_calls = Vec::new();
    if let Some(message) = &response.message {
        for block in &message.content {
            match block {
                AiContent::Text { text: part } => text.push_str(part),
                AiContent::ToolUse {
                    call_id,
                    name,
                    args,
                } => tool_calls.push(encode_tool_call(call_id, name, args)),
                AiContent::ProviderState { value, .. }
                    if value.get("type").and_then(Value::as_str) == Some(REFUSAL_STATE_TYPE) =>
                {
                    if let Some(part) = value.get("refusal").and_then(Value::as_str) {
                        refusal.get_or_insert_with(String::new).push_str(part);
                    }
                }
                AiContent::Thinking { .. } | AiContent::ProviderState { .. } => {}
                AiContent::Image { .. } | AiContent::Document { .. } => {
                    return Err(ServerError::bad_gateway(
                        "unsupported_output",
                        "The model returned media output, which this Chat Completions server does not return.",
                    ))
                }
                AiContent::ToolResult { .. } => {
                    return Err(ServerError::bad_gateway(
                        "invalid_response",
                        "AICC returned a tool result in an assistant message.",
                    ))
                }
            }
        }
    } else {
        for call in &response.tool_calls {
            tool_calls.push(encode_tool_call(&call.call_id, &call.name, &call.args));
        }
    }
    let finish_reason = finish_reason(response.finish_reason.as_deref(), !tool_calls.is_empty());
    let content = if text.is_empty() && (!tool_calls.is_empty() || refusal.is_some()) {
        Value::Null
    } else {
        Value::String(text)
    };
    let mut message = json!({
        "role": "assistant",
        "content": content,
        "refusal": refusal,
    });
    if !tool_calls.is_empty() {
        message["tool_calls"] = Value::Array(tool_calls);
    }
    let mut body = json!({
        "id": response.task_id,
        "object": "chat.completion",
        "created": now_ms / 1000,
        "model": model,
        "choices": [{
            "index": 0,
            "message": message,
            "logprobs": null,
            "finish_reason": finish_reason,
        }],
    });
    if let Some(usage) = &response.usage {
        body["usage"] = encode_chat_usage(usage);
    }
    Ok(body)
}

// ---------------------------------------------------------------------------
// Embeddings.

pub(crate) fn decode_embeddings(
    body: &[u8],
) -> Result<(EmbeddingTextRequest, EncodingFormat), ServerError> {
    let body = parse_object(body)?;
    let model = decode_model(&body)?;
    check_params(&body, EMBEDDINGS_PARAMS)?;
    let inputs = match req(&body, "input", "")? {
        Value::String(text) => vec![(text.as_str(), "input".to_string())],
        Value::Array(items) => {
            if items.is_empty() {
                return Err(ServerError::invalid_value(
                    "input",
                    "must not be an empty array.",
                ));
            }
            items
                .iter()
                .enumerate()
                .map(|(position, item)| match item {
                    Value::String(text) => Ok((text.as_str(), index("input", position))),
                    Value::Number(_) | Value::Array(_) => Err(ServerError::unsupported_value(
                        "input",
                        "AICC does not take token arrays; send the text.",
                    )),
                    _ => Err(ServerError::invalid_type(
                        &index("input", position),
                        "a string",
                    )),
                })
                .collect::<Result<Vec<_>, _>>()?
        }
        _ => {
            return Err(ServerError::invalid_type(
                "input",
                "a string or an array of strings",
            ))
        }
    };
    let items = inputs
        .into_iter()
        .map(|(text, path)| {
            if text.is_empty() {
                return Err(ServerError::invalid_value(
                    &path,
                    "must not be an empty string.",
                ));
            }
            Ok(EmbeddingTextItem::Text {
                text: text.to_string(),
                id: None,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let dimensions = opt_positive_integer(&body, "dimensions")?
        .map(|dimensions| {
            u32::try_from(dimensions)
                .map_err(|_| ServerError::invalid_value("dimensions", "is too large."))
        })
        .transpose()?;
    let format = match opt_str(&body, "encoding_format", "")? {
        None | Some("float") => EncodingFormat::Float,
        Some("base64") => EncodingFormat::Base64,
        Some(other) => {
            return Err(ServerError::invalid_value(
                "encoding_format",
                format!("`{other}` is not `float` or `base64`."),
            ))
        }
    };
    let mut request = EmbeddingTextRequest::new(model, items);
    request.dimensions = dimensions;
    // The vectors come back inline, never as an artifact.
    request.prefer_artifact = Some(Value::Bool(false));
    Ok((request, format))
}

/// The shortest decimal that reads back as the same `f32`.
fn embedding_number(value: f32) -> Option<Value> {
    let shortest = value.to_string().parse::<f64>().ok()?;
    serde_json::Number::from_f64(shortest).map(Value::Number)
}

pub(crate) fn encode_embeddings(
    model: &str,
    response: &EmbeddingTextResponse,
    format: EncodingFormat,
    now_ms: u64,
) -> Result<Value, ServerError> {
    let facts = RequestFacts {
        model: Some(model),
        input_param: Some("input"),
    };
    check_status(
        response.status,
        response.error.as_ref(),
        &response.task_id,
        facts,
        now_ms,
    )?;
    if response.data.is_empty() {
        return Err(if response.data_resource.is_some() {
            ServerError::bad_gateway(
                "unsupported_output",
                "AICC returned the embeddings as an artifact instead of inline data.",
            )
        } else {
            ServerError::bad_gateway("invalid_response", "AICC returned no embeddings.")
        });
    }
    let mut rows = response.data.iter().collect::<Vec<_>>();
    rows.sort_by_key(|row| row.index);
    let data = rows
        .into_iter()
        .map(|row| {
            let embedding = match format {
                EncodingFormat::Float => Value::Array(
                    row.embedding
                        .iter()
                        .map(|value| embedding_number(*value))
                        .collect::<Option<Vec<_>>>()
                        .ok_or_else(|| {
                            ServerError::bad_gateway(
                                "invalid_response",
                                "AICC returned an embedding that is not a finite number.",
                            )
                        })?,
                ),
                EncodingFormat::Base64 => Value::String(
                    STANDARD.encode(
                        row.embedding
                            .iter()
                            .flat_map(|value| value.to_le_bytes())
                            .collect::<Vec<_>>(),
                    ),
                ),
            };
            Ok(json!({
                "object": "embedding",
                "index": row.index,
                "embedding": embedding,
            }))
        })
        .collect::<Result<Vec<_>, ServerError>>()?;
    let usage = response.usage.as_ref();
    let prompt = usage
        .and_then(|usage| usage.input_tokens.or(usage.total_tokens))
        .unwrap_or(0);
    let total = usage.and_then(|usage| usage.total_tokens).unwrap_or(prompt);
    Ok(json!({
        "object": "list",
        "data": data,
        "model": model,
        "usage": {"prompt_tokens": prompt, "total_tokens": total},
    }))
}

// ---------------------------------------------------------------------------
// Models.

/// The exact models of the Provider view this server can run: one of its
/// API types with an immediate execution mode. Availability is not a
/// filter: a model that is down right now answers 503, it does not vanish.
pub(crate) fn encode_models(view: &AiccProviderView) -> Value {
    let data = served_models(view, Family::OpenAi)
        .map(model_object)
        .collect::<Vec<_>>();
    json!({"object": "list", "data": data})
}

/// `GET /models/{model}`: one model of the listing; any other name is the
/// usual "does not exist or you do not have access".
pub(crate) fn encode_model(view: &AiccProviderView, model: &str) -> Result<Value, ServerError> {
    served_models(view, Family::OpenAi)
        .find(|served| served.exact_model == model)
        .map(model_object)
        .ok_or_else(|| ServerError::model_not_found(model))
}

fn model_object(model: &AiccProviderViewModel) -> Value {
    json!({
        "id": model.exact_model,
        "object": "model",
        "created": 0,
        "owned_by": model.provider_instance_name,
    })
}

/// The exact models of the Provider view with an operation one of the
/// family's endpoints runs, each once, in view order.
pub(super) fn served_models(
    view: &AiccProviderView,
    family: Family,
) -> impl Iterator<Item = &AiccProviderViewModel> {
    let mut seen = BTreeSet::new();
    view.models
        .iter()
        .filter(move |model| {
            model
                .operations
                .iter()
                .any(|operation| serves(family, operation))
        })
        .filter(move |model| seen.insert(model.exact_model.clone()))
}

#[cfg(test)]
#[path = "openai_tests.rs"]
mod tests;
