use crate::AppDoc;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

pub const INVOKE_HANDLER_SCHEMA_VERSION: u32 = 1;

/// The App page that handles an intent such as `app.install` or `file.saveas`, at
/// `users/<user>/invoke/<action>` (that user's choice) or `system/invoke/<action>` (the Zone's).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InvokeHandler {
    pub schema_version: u32,
    pub app: String,
    /// A page of the App: an absolute path without query, fragment or escapes.
    pub path: String,
}

impl InvokeHandler {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let h: Self = serde_json::from_str(raw).map_err(|e| e.to_string())?;
        if h.schema_version != INVOKE_HANDLER_SCHEMA_VERSION {
            return Err(format!("unsupported intent handler schema {}", h.schema_version));
        }
        if h.app.is_empty()
            || h.app.len() > 255
            || matches!(h.app.as_str(), "." | "..")
            || !h.app.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.@-".contains(&b))
        {
            return Err(format!("invalid intent handler App {:?}", h.app));
        }
        if !h.path.starts_with('/')
            || h.path.starts_with("//")
            || h.path.len() > 4096
            || h.path.contains(['?', '#', '\\', '%'])
            || h.path.chars().any(char::is_control)
            || h.path.split('/').any(|part| matches!(part, "." | ".."))
        {
            return Err(format!("invalid intent handler path {:?}", h.path));
        }
        Ok(h)
    }
}

pub fn validate_content_handlers(doc: &AppDoc) -> Result<(), String> {
    if doc.content_handlers.is_empty() {
        return Ok(());
    }
    if doc.pkg_list.web.is_none()
        && !doc
            .service_config_tips
            .service_endpoints
            .contains_key("www")
    {
        return Err("content handlers require a Web host".into());
    }
    let mut ids = HashSet::new();
    for h in &doc.content_handlers {
        let id = h["handler_id"]
            .as_str()
            .filter(|s| {
                !s.is_empty()
                    && s.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            })
            .ok_or("invalid handler_id")?;
        if !ids.insert(id) {
            return Err("duplicate handler_id".into());
        }
        if h["version"].as_u64().unwrap_or(0) == 0 {
            return Err("invalid handler version".into());
        }
        let selectors = h["selectors"]
            .as_array()
            .filter(|s| !s.is_empty())
            .ok_or("missing selectors")?;
        for s in selectors {
            if !s.is_object()
                || !["mime", "objType", "schema", "ext"]
                    .iter()
                    .any(|k| s.get(k).is_some())
            {
                return Err("invalid selector".into());
            }
            for key in ["mime", "objType", "schema"] {
                if let Some(v) = s.get(key) {
                    if !v.as_str().is_some_and(|s| !s.is_empty())
                        && !v.as_array().is_some_and(|a| {
                            !a.is_empty()
                                && a.iter().all(|i| i.as_str().is_some_and(|s| !s.is_empty()))
                        })
                    {
                        return Err(format!("invalid selector {key}"));
                    }
                }
            }
            if s.get("maxSize").is_some_and(|v| v.as_u64().is_none()) {
                return Err("invalid maxSize".into());
            }
        }
        let intents = h["intents"]
            .as_object()
            .filter(|intents| !intents.is_empty())
            .ok_or("missing intents")?;
        for (intent, binding) in intents {
            if intent != "open" && intent != "share" {
                return Err("only open and share are supported".into());
            }
            validate_binding(intent, binding)?;
        }
        if let Some(permissions) = h.get("permissions") {
            for p in permissions
                .as_array()
                .ok_or("invalid handler permissions")?
            {
                let scope = p
                    .as_str()
                    .ok_or("handler permissions must be scope strings")?;
                if !doc.permissions.iter().any(|p| p.scope_path == scope) {
                    return Err("handler permission exceeds App permissions".into());
                }
            }
        }
    }
    Ok(())
}

fn validate_binding(intent: &str, binding: &Value) -> Result<(), String> {
    if binding["entry"]["type"] != "web" {
        return Err(format!("{intent} entry must be web"));
    }
    let path = binding["entry"]["path"].as_str().ok_or("missing entry path")?;
    let lower = path.to_ascii_lowercase();
    if !path.starts_with('/')
        || path.starts_with("//")
        || path.contains("..")
        || path.contains('\\')
        || path.contains("://")
        || path.contains('#')
        || path.chars().any(char::is_control)
        || lower.contains("%2e")
        || lower.contains("%2f")
        || lower.contains("%5c")
    {
        return Err("unsafe entry path".into());
    }
    if let Some(priority) = binding.get("priority") {
        if !priority.as_u64().is_some_and(|n| n <= 80) {
            return Err("third-party priority must be 0..80".into());
        }
    }
    if binding.get("window").is_some_and(|v| v != "new" && v != "reuse") {
        return Err("invalid window policy".into());
    }
    if binding.get("multiSource").is_some_and(|v| !v.is_boolean()) {
        return Err("invalid multiSource".into());
    }
    if binding.get("modes").is_some_and(|v| {
        !v.as_array()
            .is_some_and(|a| !a.is_empty() && a.iter().all(|m| m == "view" || m == "edit"))
    }) {
        return Err("invalid modes".into());
    }
    Ok(())
}

/// What the system itself does with content, by the key of the registry.
pub fn system_content_handlers() -> Vec<(String, Value)> {
    let share = |id: &str, target: &str, selectors: Value, priority: u32| {
        serde_json::json!({"provider":"system", "handler_id":id, "handler_version":1,
            "selectors":selectors, "enabled":true, "registered_at":0, "permissions":[],
            "intents":{"share":{"entry":{"type":"builtin","target":target},"window":"reuse","multiSource":true,"priority":priority}}})
    };
    let media = serde_json::json!({"mime":["text/plain","text/uri-list","image/*","video/*","audio/*"]});
    let file = serde_json::json!({"objType":"cyfile"});
    [
        preview_content_handler(),
        share("share-message", "messagehub", serde_json::json!([media, file, {"mime":"*/*"}]), 90),
        share("share-post", "homestation", serde_json::json!([media]), 85),
        share("share-save", "files", serde_json::json!([file]), 80),
        share("share-aiws", "aiworkspace", serde_json::json!([file]), 75),
    ]
    .into_iter()
    .map(|handler| (format!("system#{}", handler["handler_id"].as_str().unwrap_or_default()), handler))
    .collect()
}

fn preview_content_handler() -> Value {
    serde_json::json!({"provider":"system", "handler_id":"preview", "handler_version":1,
        "selectors":[{"mime":"*/*"}], "enabled":true, "registered_at":0, "permissions":[],
        "intents":{"open":{"entry":{"type":"builtin","target":"preview"},"modes":["view"],"fidelity":"partial","window":"reuse","priority":90}}})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn handlers_are_part_of_identity_and_reject_unsafe_entries() {
        use ndn_lib::NamedObject;
        let mut doc: AppDoc =
            serde_json::from_str(include_str!("../testdata/appdoc-v1.json")).unwrap();
        let before = doc.gen_obj_id().0;
        doc.content_handlers = vec![
            json!({"handler_id":"editor","version":1,"selectors":[{"mime":"text/*"}],"intents":{"open":{"entry":{"type":"web","path":"/open?src={source}"},"priority":60}}}),
        ];
        assert_ne!(before, doc.gen_obj_id().0);
        let roundtrip: AppDoc =
            serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
        assert_eq!(doc.content_handlers, roundtrip.content_handlers);
        if doc.pkg_list.web.is_none() {
            doc.pkg_list.web =
                Some(serde_json::from_value(json!({"pkg_id":"example.web#0.1.0"})).unwrap());
        }
        assert!(validate_content_handlers(&doc).is_ok());
        doc.content_handlers[0]["intents"]["open"]["entry"]["path"] = json!("//evil.example/open");
        assert!(validate_content_handlers(&doc).is_err());
    }

    #[test]
    fn declarations_follow_the_vectors_shared_with_the_websdk() {
        let vectors: Value =
            serde_json::from_str(include_str!("../tests/content_handler_vectors.json")).unwrap();
        let mut doc: AppDoc =
            serde_json::from_str(include_str!("../testdata/appdoc-v1.json")).unwrap();
        doc.pkg_list.web =
            Some(serde_json::from_value(json!({"pkg_id":"example.web#0.1.0"})).unwrap());
        doc.permissions = serde_json::from_value(json!([{
            "scope_path": vectors["permissions"][0], "required": true, "actions": ["read"]
        }]))
        .unwrap();
        for case in vectors["cases"].as_array().unwrap() {
            doc.content_handlers = case["content_handlers"].as_array().unwrap().clone();
            let result = validate_content_handlers(&doc);
            assert_eq!(result.is_ok(), case["valid"] == true, "{}: {result:?}", case["name"]);
        }
    }

    #[test]
    fn the_system_takes_what_is_shared() {
        let handlers = system_content_handlers();
        let keys: Vec<_> = handlers.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(
            keys,
            ["system#preview", "system#share-message", "system#share-post", "system#share-save", "system#share-aiws"]
        );
        for (_, handler) in &handlers[1..] {
            assert_eq!(handler["intents"]["share"]["entry"]["type"], "builtin");
            assert_eq!(handler["intents"]["share"]["multiSource"], true);
        }
    }
}
