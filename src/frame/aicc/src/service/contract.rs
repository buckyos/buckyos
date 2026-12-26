//! The AICC contract (notepads/aicc-zone-aicc-provider-todo.md §4.8): from
//! the 0.7.0 release on, the inference methods, the Provider view,
//! `artifact/open` and the protocol servers only grow. A caller that declares
//! an older contract version gets responses without what came later.

use serde_json::Value;

/// A response field added after contract version 1: `(method, JSON pointer
/// of the field, first contract version that has it)`. Empty at version 1;
/// every later addition to a covered response gets a row here.
pub(crate) const RESPONSE_FIELDS_SINCE: &[(&str, &str, u32)] = &[(
    buckyos_api::ai_methods::ROUTE_RESOLVE,
    "/supports_task_input_omission",
    crate::protocol::aicc_krpc::TASK_INPUT_OMISSION_SINCE,
)];

/// Removes from `result` what `version` cannot parse.
pub(crate) fn downgrade_response(
    fields: &[(&str, &str, u32)],
    method: &str,
    version: u32,
    result: &mut Value,
) {
    for (field_method, pointer, since) in fields {
        if *field_method != method || version >= *since {
            continue;
        }
        let Some((parent, name)) = pointer.rsplit_once('/') else {
            continue;
        };
        if let Some(object) = result.pointer_mut(parent).and_then(Value::as_object_mut) {
            object.remove(name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_older_caller_does_not_see_later_fields() {
        let fields = [("chat.completions.create", "/usage/thinking_seconds", 2)];
        let mut result = json!({"usage": {"input_tokens": 3, "thinking_seconds": 1.5}});
        downgrade_response(&fields, "chat.completions.create", 2, &mut result);
        assert_eq!(result["usage"]["thinking_seconds"], 1.5);
        downgrade_response(&fields, "embedding.text", 1, &mut result);
        assert_eq!(result["usage"]["thinking_seconds"], 1.5);
        downgrade_response(&fields, "chat.completions.create", 1, &mut result);
        assert_eq!(result, json!({"usage": {"input_tokens": 3}}));
    }

    #[test]
    fn only_v3_and_later_advertise_task_input_omission() {
        let mut result: Value = serde_json::from_str(include_str!(
            "../protocol/testdata/aicc_contract/v3/responses/route.resolve.json"
        ))
        .unwrap();
        downgrade_response(RESPONSE_FIELDS_SINCE, "route.resolve", 3, &mut result);
        assert_eq!(result["supports_task_input_omission"], true);
        downgrade_response(RESPONSE_FIELDS_SINCE, "route.resolve", 2, &mut result);
        assert!(result.get("supports_task_input_omission").is_none());
        let legacy: buckyos_api::RouteResolveResponse = serde_json::from_value(result).unwrap();
        assert!(!legacy.supports_task_input_omission);
    }
}
