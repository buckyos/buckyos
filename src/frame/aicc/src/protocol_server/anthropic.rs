//! Anthropic family (`https://<zone>/kapi/aicc/anthropic`, the base URL the
//! Anthropic SDKs take): Messages without streaming, and Models.
//!
//! Same strict rules as the OpenAI family. Errors use Anthropic's error body
//! with the type taken from the HTTP status. The key comes in `x-api-key`
//! (or `Authorization: Bearer`); `anthropic-version` and `anthropic-beta`
//! are accepted and not used.
//!
//! Thinking blocks are returned with their signature. Sent back, they are
//! unbound Provider state, which AICC drops before any Provider sees it
//! (`protocol/provider_state.rs`): AICC replays reasoning only from its own
//! records, never from what a caller hands in.

use std::collections::HashMap;

use buckyos_api::{
    AiContent, AiMessage, AiRole, AiToolResultContent, AiToolSpec, AiUsage, AiccProviderView,
    LlmChatInvokeRequest, LlmChatInvokeResponse, LlmResponseFormat, ProviderStateCoordinate,
    ResourceRef,
};
use serde_json::{json, Map, Value};

use super::openai::{
    as_object, as_str, check_keys, check_status, decode_model, get, index, join, opt_bool,
    opt_number_in, opt_positive_integer, opt_str, parse_object, req, req_str, rule, rule_for,
    served_models, ParamKind, ParamRule, NOT_STREAMING,
};
use super::{
    normalized, rpc_error, Call, Family, ProtocolBackend, RequestFacts, ServerError, ServerReply,
};

use ParamKind::{DefaultOnly, Ignored, Mapped, Refused};

/// Provider-state namespace of Claude blocks, the one the Claude client uses.
const CLAUDE_NAMESPACE: &str = "claude";
const NO_CACHE: &str = "AICC does not map prompt caching; remove `cache_control`";

/// `POST /v1/messages` (anthropic-sdk-python `message_create_params.py`,
/// 2026-11).
pub(crate) const MESSAGES_PARAMS: &[ParamRule] = &[
    rule("model", Mapped, "`exact_model`：只接受精确模型名，其它值 404", ""),
    rule("max_tokens", Mapped, "`max_output_tokens`", ""),
    rule("messages", Mapped, "`messages`：`user`、`assistant`，内容块见下文", ""),
    rule("system", Mapped, "开头的 `system` 消息：字符串或 `text` 块", ""),
    rule("stop_sequences", Mapped, "`stop`", ""),
    rule("temperature", Mapped, "`temperature`（0–1）", ""),
    rule("top_p", Mapped, "`top_p`（0–1）", ""),
    rule("tools", Mapped, "`tools`：只接受自定义工具（`input_schema`）；服务端工具拒绝", ""),
    rule("output_config", Mapped, "`format`（`json_schema`）是 `response_format`；`effort` 拒绝", ""),
    rule("tool_choice", DefaultOnly, "`{\"type\": \"auto\"}`；没有 `tools` 时也接受 `none`", "AICC lets the model decide whether to call a tool; only `auto` is accepted (or `none` without tools)"),
    rule("service_tier", DefaultOnly, "`auto`", "the service tier is the upstream Provider's setting; only `auto` is accepted"),
    rule("stream", DefaultOnly, "`false`：AICC 不支持流式", NOT_STREAMING),
    rule("metadata", Ignored, "只接受 `user_id`：最终用户标识，不传给 Provider", ""),
    rule("thinking", Refused, "推理档位由精确模型（及其 variant）决定", "AICC does not map `thinking`; reasoning is a property of the exact model, choose it from /v1/models"),
    rule("top_k", Refused, "AICC 没有这个字段", "AICC does not map top_k"),
    rule("cache_control", Refused, "缓存由 Provider 自己决定；内容块里的 `cache_control` 同样拒绝", NO_CACHE),
    rule("container", Refused, "AICC 没有这个字段", "AICC does not run containers"),
    rule("mcp_servers", Refused, "AICC 没有这个字段", "AICC does not connect MCP servers"),
    rule("context_management", Refused, "AICC 没有这个字段", "AICC does not manage the context for the model"),
    rule("diagnostics", Refused, "AICC 没有这个字段", "AICC does not map diagnostics"),
    rule("inference_geo", Refused, "AICC 没有这个字段", "where the model runs is the upstream Provider's setting"),
    rule("speed", Refused, "AICC 没有这个字段", "AICC does not map the speed setting"),
    rule("user_profile_id", Refused, "AICC 没有这个字段", "AICC does not map user profiles"),
    rule("workspace_id", Refused, "AICC 没有这个字段", "AICC has no workspaces"),
];

/// `GET /v1/models` query.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const MODELS_QUERY_PARAMS: &[ParamRule] = &[
    rule("limit", Mapped, "每页个数，1–1000，默认 20", ""),
    rule("after_id", Mapped, "从这个模型之后开始", ""),
    rule("before_id", Mapped, "到这个模型之前为止", ""),
    rule(
        "beta",
        Ignored,
        "SDK 的 beta 命名空间带的 `true`，不使用",
        "",
    ),
];

/// AICC `finish_reason` (lowercase) → Anthropic `stop_reason`; anything
/// else is `end_turn`.
pub(crate) const STOP_REASONS: &[(&str, &str)] = &[
    ("end_turn", "end_turn"),
    ("stop", "end_turn"),
    ("max_tokens", "max_tokens"),
    ("length", "max_tokens"),
    ("stop_sequence", "stop_sequence"),
    ("tool_use", "tool_use"),
    ("tool_calls", "tool_use"),
    ("function_call", "tool_use"),
    ("pause_turn", "pause_turn"),
    ("refusal", "refusal"),
    ("content_filter", "refusal"),
];

// ---------------------------------------------------------------------------
// Request.

fn check_params(body: &Map<String, Value>) -> Result<(), ServerError> {
    for (key, value) in body {
        let Some(rule) = MESSAGES_PARAMS.iter().find(|rule| rule.name == key) else {
            return Err(ServerError::unknown_parameter(key));
        };
        if rule.kind == Refused && !value.is_null() {
            return Err(ServerError::unsupported_parameter(key, rule.reason));
        }
    }
    if let Some(metadata) = get(body, "metadata") {
        let metadata = as_object(metadata, "metadata")?;
        check_keys(metadata, &["user_id"], "metadata")?;
        opt_str(metadata, "user_id", "metadata")?;
    }
    Ok(())
}

fn refuse_cache_control(map: &Map<String, Value>, path: &str) -> Result<(), ServerError> {
    if get(map, "cache_control").is_some() {
        return Err(ServerError::unsupported_parameter(
            &join(path, "cache_control"),
            NO_CACHE,
        ));
    }
    Ok(())
}

fn refuse_citations(map: &Map<String, Value>, path: &str) -> Result<(), ServerError> {
    let enabled = match get(map, "citations") {
        None => false,
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(config)) => config.get("enabled").and_then(Value::as_bool) == Some(true),
        Some(_) => true,
    };
    if enabled {
        return Err(ServerError::unsupported_parameter(
            &join(path, "citations"),
            "AICC does not map citations",
        ));
    }
    Ok(())
}

/// A `text` block.
fn decode_text_block(map: &Map<String, Value>, path: &str) -> Result<String, ServerError> {
    check_keys(map, &["type", "text", "cache_control", "citations"], path)?;
    refuse_cache_control(map, path)?;
    refuse_citations(map, path)?;
    Ok(req_str(map, "text", path)?.to_string())
}

/// `source` of an image or document block.
fn decode_source(value: &Value, path: &str, document: bool) -> Result<ResourceRef, ServerError> {
    let map = as_object(value, path)?;
    match req_str(map, "type", path)? {
        "base64" => {
            check_keys(map, &["type", "media_type", "data"], path)?;
            let mime = req_str(map, "media_type", path)?;
            Ok(ResourceRef::base64(
                mime.to_string(),
                req_str(map, "data", path)?.to_string(),
            ))
        }
        "url" => {
            check_keys(map, &["type", "url"], path)?;
            let url = req_str(map, "url", path)?;
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                return Err(ServerError::invalid_value(
                    &join(path, "url"),
                    "must be an http(s) URL.",
                ));
            }
            Ok(ResourceRef::url(url.to_string(), None))
        }
        "text" if document => {
            check_keys(map, &["type", "media_type", "data"], path)?;
            if let Some(mime) = opt_str(map, "media_type", path)? {
                if mime != "text/plain" {
                    return Err(ServerError::invalid_value(
                        &join(path, "media_type"),
                        "must be `text/plain`.",
                    ));
                }
            }
            use base64::Engine;
            let data = req_str(map, "data", path)?;
            Ok(ResourceRef::base64(
                "text/plain".to_string(),
                base64::engine::general_purpose::STANDARD.encode(data.as_bytes()),
            ))
        }
        "file" => Err(ServerError::unsupported_value(
            &join(path, "type"),
            "AICC has no file store; send the content as base64 or a URL.",
        )),
        "content" if document => Err(ServerError::unsupported_value(
            &join(path, "type"),
            "AICC takes a document as base64, a URL or plain text.",
        )),
        other => Err(ServerError::invalid_value(
            &join(path, "type"),
            format!("`{other}` is not a source type here."),
        )),
    }
}

fn decode_image_block(map: &Map<String, Value>, path: &str) -> Result<ResourceRef, ServerError> {
    check_keys(map, &["type", "source", "cache_control"], path)?;
    refuse_cache_control(map, path)?;
    decode_source(req(map, "source", path)?, &join(path, "source"), false)
}

fn decode_document_block(map: &Map<String, Value>, path: &str) -> Result<AiContent, ServerError> {
    check_keys(
        map,
        &[
            "type",
            "source",
            "title",
            "context",
            "citations",
            "cache_control",
        ],
        path,
    )?;
    refuse_cache_control(map, path)?;
    refuse_citations(map, path)?;
    if get(map, "context").is_some() {
        return Err(ServerError::unsupported_parameter(
            &join(path, "context"),
            "AICC documents carry no context; put it in a text block",
        ));
    }
    Ok(AiContent::Document {
        source: decode_source(req(map, "source", path)?, &join(path, "source"), true)?,
        title: opt_str(map, "title", path)?.map(str::to_string),
    })
}

/// `content` as a string or an array of blocks.
fn blocks<'a>(
    value: &'a Value,
    path: &str,
) -> Result<Vec<(String, &'a Map<String, Value>)>, ServerError> {
    let items = value
        .as_array()
        .ok_or_else(|| ServerError::invalid_type(path, "a string or an array of content blocks"))?;
    items
        .iter()
        .enumerate()
        .map(|(position, item)| {
            let block_path = index(path, position);
            Ok((block_path.clone(), as_object(item, &block_path)?))
        })
        .collect()
}

fn decode_tool_result(map: &Map<String, Value>, path: &str) -> Result<AiMessage, ServerError> {
    check_keys(
        map,
        &[
            "type",
            "tool_use_id",
            "content",
            "is_error",
            "cache_control",
        ],
        path,
    )?;
    refuse_cache_control(map, path)?;
    let call_id = req_str(map, "tool_use_id", path)?;
    if call_id.trim().is_empty() {
        return Err(ServerError::invalid_value(
            &join(path, "tool_use_id"),
            "must not be empty.",
        ));
    }
    let content_path = join(path, "content");
    let content = match get(map, "content") {
        None => Vec::new(),
        Some(Value::String(text)) => vec![AiToolResultContent::text(text.clone())],
        Some(value) => blocks(value, &content_path)?
            .into_iter()
            .map(
                |(block_path, block)| match req_str(block, "type", &block_path)? {
                    "text" => Ok(AiToolResultContent::text(decode_text_block(
                        block,
                        &block_path,
                    )?)),
                    "image" => Ok(AiToolResultContent::Image {
                        source: decode_image_block(block, &block_path)?,
                    }),
                    "document" => match decode_document_block(block, &block_path)? {
                        AiContent::Document { source, title } => {
                            Ok(AiToolResultContent::Document { source, title })
                        }
                        _ => unreachable!("a document block decodes to a document"),
                    },
                    other => Err(ServerError::unsupported_value(
                        &join(&block_path, "type"),
                        format!(
                            "AICC tool results take text, images and documents, not `{other}`."
                        ),
                    )),
                },
            )
            .collect::<Result<_, _>>()?,
    };
    Ok(AiMessage::new(
        AiRole::Tool,
        vec![AiContent::ToolResult {
            call_id: call_id.to_string(),
            content,
            is_error: opt_bool(map, "is_error")?.unwrap_or(false),
        }],
    ))
}

/// A `user` message: its `tool_result` blocks become `tool` messages ahead
/// of the rest of the message.
fn decode_user(content: &Value, path: &str) -> Result<Vec<AiMessage>, ServerError> {
    if let Value::String(text) = content {
        return Ok(vec![AiMessage::text(AiRole::User, text.clone())]);
    }
    let mut messages = Vec::new();
    let mut rest = Vec::new();
    for (block_path, block) in blocks(content, path)? {
        match req_str(block, "type", &block_path)? {
            "text" => rest.push(AiContent::text(decode_text_block(block, &block_path)?)),
            "image" => rest.push(AiContent::Image {
                source: decode_image_block(block, &block_path)?,
            }),
            "document" => rest.push(decode_document_block(block, &block_path)?),
            "tool_result" => {
                if !rest.is_empty() {
                    return Err(ServerError::invalid_value(
                        &block_path,
                        "`tool_result` blocks must come before other content.",
                    ));
                }
                messages.push(decode_tool_result(block, &block_path)?);
            }
            other => {
                return Err(ServerError::unsupported_value(
                    &join(&block_path, "type"),
                    format!("AICC does not take `{other}` blocks in user messages."),
                ))
            }
        }
    }
    if !rest.is_empty() {
        messages.push(AiMessage::new(AiRole::User, rest));
    }
    Ok(messages)
}

fn decode_assistant(content: &Value, path: &str) -> Result<AiMessage, ServerError> {
    if let Value::String(text) = content {
        return Ok(AiMessage::text(AiRole::Assistant, text.clone()));
    }
    let mut result = Vec::new();
    for (block_path, block) in blocks(content, path)? {
        match req_str(block, "type", &block_path)? {
            "text" => result.push(AiContent::text(decode_text_block(block, &block_path)?)),
            "tool_use" => {
                check_keys(
                    block,
                    &["type", "id", "name", "input", "cache_control"],
                    &block_path,
                )?;
                refuse_cache_control(block, &block_path)?;
                let input = as_object(
                    req(block, "input", &block_path)?,
                    &join(&block_path, "input"),
                )?;
                result.push(AiContent::ToolUse {
                    call_id: req_str(block, "id", &block_path)?.to_string(),
                    name: req_str(block, "name", &block_path)?.to_string(),
                    args: input.clone().into_iter().collect::<HashMap<_, _>>(),
                });
            }
            "thinking" => {
                check_keys(block, &["type", "thinking", "signature"], &block_path)?;
                result.push(AiContent::Thinking {
                    source: ProviderStateCoordinate::unbound(),
                    summary: None,
                    text: Some(req_str(block, "thinking", &block_path)?.to_string()),
                    provider_metadata: Some(
                        json!({"signature": req_str(block, "signature", &block_path)?}),
                    ),
                });
            }
            "redacted_thinking" => {
                check_keys(block, &["type", "data"], &block_path)?;
                req_str(block, "data", &block_path)?;
                result.push(AiContent::ProviderState {
                    source: ProviderStateCoordinate::unbound(),
                    provider: CLAUDE_NAMESPACE.to_string(),
                    value: Value::Object(block.clone()),
                });
            }
            other => {
                return Err(ServerError::unsupported_value(
                    &join(&block_path, "type"),
                    format!("AICC does not take `{other}` blocks in assistant messages."),
                ))
            }
        }
    }
    Ok(AiMessage::new(AiRole::Assistant, result))
}

fn decode_messages(body: &Map<String, Value>) -> Result<Vec<AiMessage>, ServerError> {
    let mut messages = Vec::new();
    if let Some(system) = get(body, "system") {
        let content = match system {
            Value::String(text) => vec![AiContent::text(text.clone())],
            other => blocks(other, "system")?
                .into_iter()
                .map(
                    |(block_path, block)| match req_str(block, "type", &block_path)? {
                        "text" => Ok(AiContent::text(decode_text_block(block, &block_path)?)),
                        other => Err(ServerError::invalid_value(
                            &join(&block_path, "type"),
                            format!("system blocks are `text`, not `{other}`."),
                        )),
                    },
                )
                .collect::<Result<_, _>>()?,
        };
        messages.push(AiMessage::new(AiRole::System, content));
    }
    let list = req(body, "messages", "")?
        .as_array()
        .ok_or_else(|| ServerError::invalid_type("messages", "an array"))?;
    if list.is_empty() {
        return Err(ServerError::invalid_value(
            "messages",
            "at least one message is required.",
        ));
    }
    for (position, message) in list.iter().enumerate() {
        let path = index("messages", position);
        let map = as_object(message, &path)?;
        check_keys(map, &["role", "content"], &path)?;
        let content = req(map, "content", &path)?;
        let content_path = join(&path, "content");
        let decoded = match req_str(map, "role", &path)? {
            "user" => decode_user(content, &content_path)?,
            "assistant" => vec![decode_assistant(content, &content_path)?],
            other => {
                return Err(ServerError::invalid_value(
                    &join(&path, "role"),
                    format!("`{other}` is not a message role (`user` or `assistant`)."),
                ))
            }
        };
        for message in decoded {
            message
                .validate()
                .map_err(|error| ServerError::invalid_value(&path, format!("{error}.")))?;
            messages.push(message);
        }
    }
    Ok(messages)
}

fn decode_tools(body: &Map<String, Value>) -> Result<Vec<AiToolSpec>, ServerError> {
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
            match opt_str(map, "type", &path)? {
                None | Some("custom") => {}
                Some(_) => {
                    return Err(ServerError::unsupported_value(
                        &join(&path, "type"),
                        "AICC only takes custom tools (with `input_schema`), not server tools.",
                    ))
                }
            }
            check_keys(
                map,
                &[
                    "type",
                    "name",
                    "description",
                    "input_schema",
                    "cache_control",
                    "strict",
                ],
                &path,
            )?;
            refuse_cache_control(map, &path)?;
            if opt_bool(map, "strict")? == Some(true) {
                return Err(ServerError::unsupported_value(
                    &join(&path, "strict"),
                    "AICC does not map strict tool use; omit `strict` or set it to false.",
                ));
            }
            let name = req_str(map, "name", &path)?;
            if name.trim().is_empty() {
                return Err(ServerError::invalid_value(
                    &join(&path, "name"),
                    "must not be empty.",
                ));
            }
            let schema = req(map, "input_schema", &path)?;
            if !schema.is_object() {
                return Err(ServerError::invalid_type(
                    &join(&path, "input_schema"),
                    "a JSON Schema object",
                ));
            }
            Ok(AiToolSpec {
                tool_type: "function".to_string(),
                name: name.to_string(),
                description: opt_str(map, "description", &path)?
                    .unwrap_or_default()
                    .to_string(),
                args_json_schema: schema.clone(),
                output_schema: None,
            })
        })
        .collect()
}

fn decode_tool_choice(body: &Map<String, Value>, has_tools: bool) -> Result<(), ServerError> {
    let Some(choice) = get(body, "tool_choice") else {
        return Ok(());
    };
    let map = as_object(choice, "tool_choice")?;
    let not_default = || {
        ServerError::unsupported_value(
            "tool_choice",
            rule_for(MESSAGES_PARAMS, "tool_choice").reason,
        )
    };
    match req_str(map, "type", "tool_choice")? {
        "auto" => {
            check_keys(map, &["type", "disable_parallel_tool_use"], "tool_choice")?;
            if opt_bool(map, "disable_parallel_tool_use")? == Some(true) {
                return Err(ServerError::unsupported_value(
                    "tool_choice.disable_parallel_tool_use",
                    "AICC cannot restrict the model to one tool call; only false is accepted.",
                ));
            }
            Ok(())
        }
        "none" if !has_tools => {
            check_keys(map, &["type"], "tool_choice")?;
            Ok(())
        }
        "none" | "any" | "tool" => Err(not_default()),
        other => Err(ServerError::invalid_value(
            "tool_choice.type",
            format!("`{other}` is not a tool choice."),
        )),
    }
}

fn decode_output_config(
    body: &Map<String, Value>,
) -> Result<Option<LlmResponseFormat>, ServerError> {
    const PATH: &str = "output_config";
    let Some(config) = get(body, PATH) else {
        return Ok(None);
    };
    let config = as_object(config, PATH)?;
    check_keys(config, &["format", "effort"], PATH)?;
    if get(config, "effort").is_some() {
        return Err(ServerError::unsupported_parameter(
            "output_config.effort",
            "the effort is a property of the exact model; choose its variant from /v1/models",
        ));
    }
    let Some(format) = get(config, "format") else {
        return Ok(None);
    };
    let format_path = join(PATH, "format");
    let format = as_object(format, &format_path)?;
    match req_str(format, "type", &format_path)? {
        "json_schema" => {
            check_keys(format, &["type", "schema"], &format_path)?;
            let schema = req(format, "schema", &format_path)?;
            if !schema.is_object() {
                return Err(ServerError::invalid_type(
                    &join(&format_path, "schema"),
                    "a JSON Schema object",
                ));
            }
            Ok(Some(LlmResponseFormat::json_schema(
                None,
                schema.clone(),
                None,
            )))
        }
        other => Err(ServerError::invalid_value(
            &join(&format_path, "type"),
            format!("`{other}` is not an output format."),
        )),
    }
}

fn decode_stop(body: &Map<String, Value>) -> Result<Vec<String>, ServerError> {
    let Some(value) = get(body, "stop_sequences") else {
        return Ok(Vec::new());
    };
    let items = value
        .as_array()
        .ok_or_else(|| ServerError::invalid_type("stop_sequences", "an array of strings"))?;
    items
        .iter()
        .enumerate()
        .map(|(position, item)| {
            let path = index("stop_sequences", position);
            let text = as_str(item, &path)?;
            if text.is_empty() {
                return Err(ServerError::invalid_value(&path, "must not be empty."));
            }
            Ok(text.to_string())
        })
        .collect()
}

pub(crate) fn decode_messages_request(body: &[u8]) -> Result<LlmChatInvokeRequest, ServerError> {
    let body = parse_object(body)?;
    let model = decode_model(&body)?;
    check_params(&body)?;
    if opt_bool(&body, "stream")? == Some(true) {
        return Err(ServerError::stream_not_supported());
    }
    if let Some(tier) = opt_str(&body, "service_tier", "")? {
        if tier != "auto" {
            return Err(ServerError::unsupported_value(
                "service_tier",
                rule_for(MESSAGES_PARAMS, "service_tier").reason,
            ));
        }
    }
    let max_tokens = opt_positive_integer(&body, "max_tokens")?
        .ok_or_else(|| ServerError::missing_parameter("max_tokens"))?;
    let messages = decode_messages(&body)?;
    let tools = decode_tools(&body)?;
    decode_tool_choice(&body, !tools.is_empty())?;
    let mut request = LlmChatInvokeRequest::new(model, messages);
    request.tools = tools;
    request.response_format = decode_output_config(&body)?;
    request.temperature = opt_number_in(&body, "temperature", 0.0, 1.0)?;
    request.top_p = opt_number_in(&body, "top_p", 0.0, 1.0)?;
    request.max_output_tokens = Some(max_tokens);
    request.stop = decode_stop(&body)?;
    Ok(request)
}

// ---------------------------------------------------------------------------
// Response.

pub(crate) fn stop_reason(aicc: Option<&str>, has_tool_use: bool) -> &'static str {
    let reason = aicc
        .map(str::to_ascii_lowercase)
        .and_then(|reason| {
            STOP_REASONS
                .iter()
                .find(|(from, _)| *from == reason)
                .map(|(_, to)| *to)
        })
        .unwrap_or("end_turn");
    match (reason, has_tool_use) {
        ("end_turn", true) => "tool_use",
        ("tool_use", false) => "end_turn",
        (reason, _) => reason,
    }
}

fn encode_usage(usage: Option<&AiUsage>) -> Value {
    let usage = usage.cloned().unwrap_or_default();
    let cache_read = usage.cache_read_input_tokens.unwrap_or(0);
    let cache_write = usage.cache_write_input_tokens.unwrap_or(0);
    // AICC's input count includes cached tokens; Anthropic's does not.
    let input = usage
        .input_tokens
        .unwrap_or(0)
        .saturating_sub(cache_read)
        .saturating_sub(cache_write);
    json!({
        "input_tokens": input,
        "output_tokens": usage.output_tokens.unwrap_or(0),
        "cache_read_input_tokens": cache_read,
        "cache_creation_input_tokens": cache_write,
    })
}

pub(crate) fn encode_message(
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
    let mut content = Vec::new();
    let tool_use = |call_id: &str, name: &str, args: &HashMap<String, Value>| {
        json!({
            "type": "tool_use",
            "id": call_id,
            "name": name,
            "input": args.iter().map(|(key, value)| (key.clone(), value.clone())).collect::<Map<_, _>>(),
        })
    };
    if let Some(message) = &response.message {
        for block in &message.content {
            match block {
                AiContent::Text { text } => content.push(json!({"type": "text", "text": text})),
                AiContent::ToolUse { call_id, name, args } => content.push(tool_use(call_id, name, args)),
                AiContent::Thinking {
                    text,
                    summary,
                    provider_metadata,
                    ..
                } => {
                    let thinking = text.clone().or_else(|| summary.clone()).unwrap_or_default();
                    let signature = provider_metadata
                        .as_ref()
                        .and_then(|metadata| metadata.get("signature"))
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    content.push(json!({"type": "thinking", "thinking": thinking, "signature": signature}));
                }
                AiContent::ProviderState { provider, value, .. }
                    if provider == CLAUDE_NAMESPACE
                        && value.get("type").and_then(Value::as_str) == Some("redacted_thinking") =>
                {
                    content.push(value.clone());
                }
                AiContent::ProviderState { .. } => {}
                AiContent::Image { .. } | AiContent::Document { .. } => {
                    return Err(ServerError::bad_gateway(
                        "unsupported_output",
                        "The model returned media output, which this Messages server does not return.",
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
            content.push(tool_use(&call.call_id, &call.name, &call.args));
        }
    }
    let has_tool_use = content.iter().any(|block| block["type"] == "tool_use");
    Ok(json!({
        "id": response.task_id,
        "type": "message",
        "role": "assistant",
        "model": model,
        "content": content,
        "stop_reason": stop_reason(response.finish_reason.as_deref(), has_tool_use),
        "stop_sequence": null,
        "usage": encode_usage(response.usage.as_ref()),
    }))
}

pub(crate) async fn messages<H: ProtocolBackend + ?Sized>(
    handler: &H,
    call: Call<'_>,
) -> Result<ServerReply, ServerError> {
    let mut request = decode_messages_request(call.body)?;
    request.idempotency_key = call.idempotency_key.clone();
    let model = request.exact_model.clone();
    let facts = RequestFacts {
        model: Some(&model),
        input_param: Some("messages"),
    };
    let request = normalized(request, LlmChatInvokeRequest::from_json, facts, call.now_ms)?;
    let response = handler
        .handle_chat_completions_create(request, call.ctx.clone())
        .await
        .map_err(|error| rpc_error(&error, facts, call.now_ms))?;
    encode_message(&model, &response, call.now_ms).map(ServerReply::ok)
}

// ---------------------------------------------------------------------------
// Models.

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ModelsQuery {
    limit: usize,
    after_id: Option<String>,
    before_id: Option<String>,
}

pub(crate) fn decode_models_query(query: &Map<String, Value>) -> Result<ModelsQuery, ServerError> {
    let limit = match opt_str(query, "limit", "")? {
        None => 20,
        Some(limit) => limit
            .parse::<usize>()
            .ok()
            .filter(|limit| (1..=1000).contains(limit))
            .ok_or_else(|| {
                ServerError::invalid_value("limit", "must be an integer from 1 to 1000.")
            })?,
    };
    let after_id = opt_str(query, "after_id", "")?.map(str::to_string);
    let before_id = opt_str(query, "before_id", "")?.map(str::to_string);
    if after_id.is_some() && before_id.is_some() {
        return Err(ServerError::invalid_value(
            "before_id",
            "cannot be combined with after_id.",
        ));
    }
    Ok(ModelsQuery {
        limit,
        after_id,
        before_id,
    })
}

fn model_info(id: &str) -> Value {
    json!({
        "type": "model",
        "id": id,
        "display_name": id,
        "created_at": "1970-01-01T00:00:00Z",
    })
}

/// `GET /v1/models`: the exact models with an operation this family runs
/// (`llm`, immediate), paged by id.
pub(crate) fn encode_models(
    view: &AiccProviderView,
    query: &ModelsQuery,
) -> Result<Value, ServerError> {
    let ids = served_models(view, Family::Anthropic)
        .map(|model| model.exact_model.as_str())
        .collect::<Vec<_>>();
    let (start, end) = match (&query.after_id, &query.before_id) {
        (Some(after), _) => {
            let start = ids
                .iter()
                .position(|id| id == after)
                .map_or(ids.len(), |at| at + 1);
            (start, (start + query.limit).min(ids.len()))
        }
        (None, Some(before)) => {
            let end = ids.iter().position(|id| id == before).unwrap_or(0);
            (end.saturating_sub(query.limit), end)
        }
        (None, None) => (0, query.limit.min(ids.len())),
    };
    let page = &ids[start..end];
    let has_more = if query.before_id.is_some() {
        start > 0
    } else {
        end < ids.len()
    };
    Ok(json!({
        "data": page.iter().map(|id| model_info(id)).collect::<Vec<_>>(),
        "has_more": has_more,
        "first_id": page.first(),
        "last_id": page.last(),
    }))
}

pub(crate) fn encode_model(view: &AiccProviderView, model: &str) -> Result<Value, ServerError> {
    served_models(view, Family::Anthropic)
        .find(|served| served.exact_model == model)
        .map(|served| model_info(&served.exact_model))
        .ok_or_else(|| ServerError::model_not_found(model))
}

#[cfg(test)]
#[path = "anthropic_tests.rs"]
mod tests;
