use serde_json::Value;

/// Post-processes a decoded value before it leaves the protocol layer: a
/// Provider that declares its own state namespace gets it in place of the
/// client's (the client's protocol family), then every provider state and
/// thinking block is bound to the call's source coordinate.
pub(crate) fn finish_provider_state(
    value: &mut Value,
    namespace: Option<&StateNamespaceRename>,
    source: &buckyos_api::ProviderStateCoordinate,
) {
    if let Some(rename) = namespace {
        rename_state_namespace(value, &rename.from, &rename.to);
    }
    bind_provider_state_source(value, source);
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct StateNamespaceRename {
    pub from: String,
    pub to: String,
}

impl StateNamespaceRename {
    pub(crate) fn for_call(
        codecs: &super::CodecRegistry,
        protocol_adapter_id: &str,
        context: &super::CodecContext,
    ) -> Option<Self> {
        let to = context.state_namespace.as_ref()?;
        let from = &codecs.adapter(protocol_adapter_id)?.protocol_family_id;
        (from != to).then(|| Self {
            from: from.clone(),
            to: to.clone(),
        })
    }
}

fn rename_state_namespace(value: &mut Value, from: &str, to: &str) {
    match value {
        Value::Array(values) => {
            for value in values {
                rename_state_namespace(value, from, to);
            }
        }
        Value::Object(values) => {
            if values.get("provider").and_then(Value::as_str) == Some(from) {
                values.insert("provider".to_owned(), Value::String(to.to_owned()));
            }
            for value in values.values_mut() {
                rename_state_namespace(value, from, to);
            }
        }
        _ => {}
    }
}

pub(crate) fn bind_provider_state_source(
    value: &mut Value,
    source: &buckyos_api::ProviderStateCoordinate,
) {
    match value {
        Value::Array(items) => {
            for item in items {
                bind_provider_state_source(item, source);
            }
        }
        Value::Object(object) => {
            if matches!(
                object.get("type").and_then(Value::as_str),
                Some("provider_state" | "thinking")
            ) {
                object.insert(
                    "source".to_string(),
                    serde_json::to_value(source).expect("provider state coordinate serializes"),
                );
            }
            for item in object.values_mut() {
                bind_provider_state_source(item, source);
            }
        }
        _ => {}
    }
}

/// Native item types whose content decode already split into canonical
/// blocks: OpenAI Responses `message` (text), `reasoning` (thinking) and
/// `function_call` (tool use); Gemini Interactions `model_output` (one block
/// per part), `thought` (thinking) and `function_call` (tool use). Replaying
/// such an item to another source would send its text a second time next to
/// the canonical block, or turn reasoning into visible text.
///
/// Matched on `type` alone: a Provider may declare its own state namespace,
/// so `provider` is not a stable key. The native items other clients keep as
/// provider state (Claude `redacted_thinking`, `server_tool_use`, Chat
/// Completions `chat_completion_refusal`, generateContent `{role, parts}`,
/// a Responses `refusal` part) carry another type or none, and keep the
/// usual fallback.
const SPLIT_NATIVE_ITEM_TYPES: [&str; 5] = [
    "message",
    "reasoning",
    "function_call",
    "model_output",
    "thought",
];

/// Thinking, and the native items decode already split into canonical blocks
/// (`SPLIT_NATIVE_ITEM_TYPES`), are only replayed to the provider instance
/// and model that produced them. Returns the request without those blocks of
/// any other (or unbound) source, or `None` when there is nothing to drop; a
/// message left empty is removed. The filter only depends on the coordinates
/// and the item type, so the prefix sent to one target stays stable across
/// requests.
pub(crate) fn drop_foreign_replay_blocks(
    call: &buckyos_api::AiccCall,
    target: &buckyos_api::ProviderStateCoordinate,
) -> Option<buckyos_api::AiccCall> {
    use buckyos_api::{AiContent, AiccCall};
    let foreign = |block: &AiContent| match block {
        AiContent::Thinking { source, .. } => !provider_state_is_native(source, target),
        AiContent::ProviderState { source, value, .. } => {
            value
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|kind| SPLIT_NATIVE_ITEM_TYPES.contains(&kind))
                && !provider_state_is_native(source, target)
        }
        _ => false,
    };
    let messages = match call {
        AiccCall::ChatCompletionsCreate(request) => &request.messages,
        AiccCall::HelperLlmChat(request) => &request.messages,
        _ => return None,
    };
    if !messages
        .iter()
        .any(|message| message.content.iter().any(foreign))
    {
        return None;
    }
    let mut filtered = call.clone();
    let messages = match &mut filtered {
        AiccCall::ChatCompletionsCreate(request) => &mut request.messages,
        AiccCall::HelperLlmChat(request) => &mut request.messages,
        _ => unreachable!("only chat calls carry messages"),
    };
    messages.retain_mut(|message| {
        message.content.retain(|block| !foreign(block));
        !message.content.is_empty()
    });
    Some(filtered)
}

pub(crate) fn provider_state_is_native(
    source: &buckyos_api::ProviderStateCoordinate,
    target: &buckyos_api::ProviderStateCoordinate,
) -> bool {
    source.is_bound() && source == target
}

pub(crate) fn foreign_provider_state_text(provider: &str, value: &Value) -> Option<String> {
    let mut parts = Vec::new();
    collect_public_text(value, &mut parts);
    if parts.is_empty() {
        return None;
    }
    Some(format!(
        "Prior {provider} provider state, degraded to text:\n{}",
        parts.join("\n")
    ))
}

fn collect_public_text(value: &Value, parts: &mut Vec<String>) {
    match value {
        Value::String(text) => push_text(parts, text),
        Value::Array(items) => {
            for item in items {
                collect_public_text(item, parts);
            }
        }
        Value::Object(object) => {
            for key in ["text", "summary", "refusal", "content", "output_text"] {
                if let Some(value) = object.get(key) {
                    collect_public_text(value, parts);
                }
            }
        }
        _ => {}
    }
}

fn push_text(parts: &mut Vec<String>, text: &str) {
    let text = text.trim();
    if !text.is_empty() {
        parts.push(text.to_string());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn declared_state_namespace_replaces_the_client_namespace_everywhere() {
        let mut value = serde_json::json!({
            "message": {"content": [{"type": "provider_state", "provider": "openai", "value": {"type": "vendor_tool"}}]},
            "provider_states": [{"provider": "openai", "value": {"type": "vendor_tool"}}],
            "delta": {"provider_state": {"provider": "openai", "value": {}}},
            "other": {"provider": "claude"}
        });
        let source = buckyos_api::ProviderStateCoordinate {
            provider_profile_id: "doubao".into(),
            adapter_type: "openai-responses".into(),
            origin_provider: "doubao".into(),
            origin_model: "model".into(),
        };
        super::finish_provider_state(
            &mut value,
            Some(&super::StateNamespaceRename {
                from: "openai".into(),
                to: "doubao".into(),
            }),
            &source,
        );
        for pointer in [
            "/message/content/0/provider",
            "/provider_states/0/provider",
            "/delta/provider_state/provider",
        ] {
            assert_eq!(
                value.pointer(pointer),
                Some(&serde_json::json!("doubao")),
                "{pointer}"
            );
        }
        assert_eq!(value["other"]["provider"], "claude");
        assert_eq!(
            value.pointer("/message/content/0/source/adapter_type"),
            Some(&serde_json::json!("openai-responses"))
        );
    }

    use super::{
        bind_provider_state_source, foreign_provider_state_text, provider_state_is_native,
    };
    use buckyos_api::ProviderStateCoordinate;
    use serde_json::json;

    #[test]
    fn extracts_public_provider_state_text() {
        let value = json!({
            "type": "reasoning",
            "summary": [{"type": "summary_text", "text": "planned"}],
            "encrypted_content": "secret",
            "content": [{"type": "output_text", "text": "visible"}]
        });
        let text = foreign_provider_state_text("openai", &value).unwrap();
        assert!(text.contains("planned"));
        assert!(text.contains("visible"));
        assert!(!text.contains("secret"));
    }

    #[test]
    fn returns_none_for_opaque_provider_state() {
        let value = json!({"type": "reasoning", "encrypted_content": "secret", "id": "rs_1"});
        assert!(foreign_provider_state_text("openai", &value).is_none());
    }

    #[test]
    fn binds_and_compares_the_complete_provider_state_coordinate() {
        let source = ProviderStateCoordinate {
            provider_profile_id: "anthropic".to_string(),
            adapter_type: "openai-responses".to_string(),
            origin_provider: "anthropic".to_string(),
            origin_model: "claude-sonnet".to_string(),
        };
        let mut value = json!({
            "output": [{
                "type": "provider_state",
                "source": ProviderStateCoordinate::unbound(),
                "provider": "openai",
                "value": {"type": "reasoning", "id": "rs_1"}
            }]
        });
        bind_provider_state_source(&mut value, &source);
        assert_eq!(value["output"][0]["source"], json!(source));
        assert!(provider_state_is_native(&source, &source));

        let mut different_adapter = source.clone();
        different_adapter.adapter_type = "claude-messages".to_string();
        assert!(!provider_state_is_native(&source, &different_adapter));

        let mut different_profile = source.clone();
        different_profile.provider_profile_id = "openrouter".to_string();
        assert!(!provider_state_is_native(&source, &different_profile));
    }

    #[test]
    fn binds_thinking_and_drops_only_foreign_thinking() {
        use buckyos_api::{AiContent, AiMessage, AiRole, AiccCall, LlmChatInvokeRequest};

        let source = ProviderStateCoordinate {
            provider_profile_id: "anthropic".to_string(),
            adapter_type: "claude-messages".to_string(),
            origin_provider: "anthropic".to_string(),
            origin_model: "claude-opus".to_string(),
        };
        let mut value = json!({"message": {"role": "assistant", "content": [
            {"type": "thinking", "text": "t", "provider_metadata": {"signature": "s"}},
            {"type": "text", "text": "a"}
        ]}});
        bind_provider_state_source(&mut value, &source);
        let message: AiMessage = serde_json::from_value(value["message"].clone()).unwrap();
        assert!(matches!(
            &message.content[0],
            AiContent::Thinking { source: bound, .. } if bound == &source
        ));

        let call = AiccCall::ChatCompletionsCreate(LlmChatInvokeRequest::new(
            "m@p",
            vec![AiMessage::text(AiRole::User, "hi"), message],
        ));
        assert!(super::drop_foreign_replay_blocks(&call, &source).is_none());

        let mut other = source.clone();
        other.provider_profile_id = "openrouter".to_string();
        let AiccCall::ChatCompletionsCreate(filtered) =
            super::drop_foreign_replay_blocks(&call, &other).unwrap()
        else {
            panic!("expected a chat call");
        };
        assert_eq!(filtered.messages.len(), 2);
        assert_eq!(filtered.messages[1].content, vec![AiContent::text("a")]);
    }

    #[test]
    fn drops_foreign_native_items_already_split_into_canonical_blocks() {
        use buckyos_api::{AiContent, AiMessage, AiRole, AiccCall, LlmChatInvokeRequest};

        let source = ProviderStateCoordinate {
            provider_profile_id: "openai".to_string(),
            adapter_type: "openai-responses".to_string(),
            origin_provider: "openai".to_string(),
            origin_model: "gpt-a".to_string(),
        };
        let mut target = source.clone();
        target.origin_model = "gpt-b".to_string();
        let state = |source: &ProviderStateCoordinate, value: serde_json::Value| {
            AiContent::ProviderState {
                source: source.clone(),
                // A declared namespace: only `type` decides.
                provider: "doubao".to_string(),
                value,
            }
        };
        let split = [
            json!({"type": "message", "content": [{"type": "output_text", "text": "a"}]}),
            json!({"type": "reasoning", "summary": [{"type": "summary_text", "text": "r"}]}),
            json!({"type": "function_call", "call_id": "c1", "name": "f", "arguments": "{}"}),
            json!({"type": "model_output", "content": [{"type": "text", "text": "a"}]}),
            json!({"type": "thought", "summary": [{"type": "text", "text": "r"}]}),
        ];
        let kept = [
            json!({"type": "refusal", "refusal": "no"}),
            json!({"type": "web_search_call", "id": "ws_1"}),
            json!({"type": "chat_completion_refusal", "refusal": "no"}),
            json!({"role": "model", "parts": [{"text": "a"}]}),
        ];
        let assistant = |source: &ProviderStateCoordinate, with_text: bool| {
            let mut content = Vec::new();
            if with_text {
                content.push(AiContent::text("a"));
            }
            content.extend(split.iter().map(|value| state(source, value.clone())));
            content.extend(kept.iter().map(|value| state(source, value.clone())));
            AiMessage::new(AiRole::Assistant, content)
        };
        // Reasoning cut off before any answer: nothing canonical to keep.
        let reasoning_only = AiMessage::new(
            AiRole::Assistant,
            vec![
                state(&source, split[1].clone()),
                state(&source, split[4].clone()),
            ],
        );
        let call = AiccCall::ChatCompletionsCreate(LlmChatInvokeRequest::new(
            "m@p",
            vec![
                AiMessage::text(AiRole::User, "one"),
                assistant(&source, true),
                AiMessage::text(AiRole::User, "two"),
                reasoning_only,
                AiMessage::text(AiRole::User, "three"),
            ],
        ));

        // The same source keeps every native item.
        assert!(super::drop_foreign_replay_blocks(&call, &source).is_none());

        let filtered = super::drop_foreign_replay_blocks(&call, &target).unwrap();
        let AiccCall::ChatCompletionsCreate(request) = &filtered else {
            panic!("expected a chat call");
        };
        assert_eq!(request.messages.len(), 4);
        let mut expected = vec![AiContent::text("a")];
        expected.extend(kept.iter().map(|value| state(&source, value.clone())));
        assert_eq!(request.messages[1].content, expected);
        assert_eq!(request.messages[3], AiMessage::text(AiRole::User, "three"));
        // What is left still degrades as before.
        assert!(foreign_provider_state_text("openai", &kept[0])
            .unwrap()
            .contains("no"));
        // Filtering is idempotent.
        assert!(super::drop_foreign_replay_blocks(&filtered, &target).is_none());

        // Unbound native items are foreign to every target.
        let unbound = AiccCall::ChatCompletionsCreate(LlmChatInvokeRequest::new(
            "m@p",
            vec![assistant(&ProviderStateCoordinate::unbound(), true)],
        ));
        let AiccCall::ChatCompletionsCreate(request) =
            super::drop_foreign_replay_blocks(&unbound, &source).unwrap()
        else {
            panic!("expected a chat call");
        };
        assert_eq!(request.messages[0].content.len(), 1 + kept.len());
    }
}
