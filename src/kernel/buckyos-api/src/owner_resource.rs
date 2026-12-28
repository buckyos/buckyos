use name_lib::ObjectProfile;

/// Effects accepted by the calendar and to-do action contracts.
pub fn action_effect<'a>(profile: &'a ObjectProfile, action: &str) -> Option<&'a str> {
    let effect = profile
        .actions
        .get(action)?
        .buckyos_action
        .as_ref()?
        .effect
        .as_deref()?;
    match (action, effect) {
        ("list" | "get_submission", "read" | "pure")
        | ("rm", "write" | "destructive")
        | ("add" | "update" | "skip" | "postpone" | "done" | "undone" | "move", "write") => {
            Some(effect)
        }
        _ => None,
    }
}

pub fn matches_slot(profile: &ObjectProfile, slot: &str) -> bool {
    (profile.extra.get("x-buckyos:slot").and_then(|v| v.as_str()) == Some(slot)
        || profile.traits.contains(&format!("buckyos.{slot}")))
        && action_effect(profile, "list").is_some()
}

pub const OWNER_RESOURCE_SCHEMA_VERSION: u32 = 1;

fn parse_record<T: serde::de::DeserializeOwned>(
    key: &str,
    raw: &str,
    expected: &str,
) -> Result<T, String> {
    let unreadable =
        |found: String| crate::completed_install::pre_release_data(key, found, expected);
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| unreadable(format!("invalid JSON ({e})")))?;
    match value.get("schema_version") {
        Some(v) if *v == OWNER_RESOURCE_SCHEMA_VERSION => {}
        other => {
            return Err(unreadable(format!(
                "schema_version {}",
                other.unwrap_or(&serde_json::Value::Null)
            )))
        }
    }
    serde_json::from_value(value).map_err(|e| unreadable(format!("an unknown layout ({e})")))
}

fn slot_name(slot: &str) -> bool {
    matches!(slot, "calendar" | "todo")
}

/// `users/<owner>/resource_bindings/<slot>`, and each revision record refs were issued under at
/// `services/control_panel/owner_records/bindings/<digest>`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceBinding {
    pub schema_version: u32,
    pub slot: String,
    pub binding_revision: u64,
    /// `default`, `disabled` or `object`.
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actions: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<ResourceBindingUpstream>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_binding: Option<String>,
}

/// The owner resource of this Zone an `object` binding forwards to.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceBindingUpstream {
    pub owner_did: String,
    pub slot: String,
    pub zone_did: String,
}

impl ResourceBinding {
    pub fn new(slot: &str, mode: &str, binding_revision: u64) -> Self {
        Self {
            schema_version: OWNER_RESOURCE_SCHEMA_VERSION,
            slot: slot.to_string(),
            binding_revision,
            mode: mode.to_string(),
            actions: None,
            provider_ref: None,
            upstream: None,
            record_binding: None,
        }
    }

    pub fn parse(key: &str, raw: &str) -> Result<Self, String> {
        const EXPECTED: &str = "a ResourceBinding with schema_version 1";
        let binding: Self = parse_record(key, raw, EXPECTED)?;
        binding
            .validate()
            .map_err(|e| crate::completed_install::pre_release_data(key, e, EXPECTED))?;
        Ok(binding)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !slot_name(&self.slot) {
            return Err(format!("slot '{}'", self.slot));
        }
        if !matches!(self.mode.as_str(), "default" | "disabled" | "object") {
            return Err(format!("mode '{}'", self.mode));
        }
        if (self.mode == "object") != self.provider_ref.is_some() {
            return Err(format!(
                "mode '{}' with provider_ref {:?}",
                self.mode, self.provider_ref
            ));
        }
        if let Some(upstream) = self.upstream.as_ref().filter(|u| !slot_name(&u.slot)) {
            return Err(format!("upstream slot '{}'", upstream.slot));
        }
        Ok(())
    }
}

/// `users/<owner>/object_aliases/<name>`: the owner's override of one object alias.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectAliasRecord {
    pub schema_version: u32,
    pub name: String,
    /// `link`, `local`, `disabled` or `default`.
    pub kind: String,
    pub alias_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
}

impl ObjectAliasRecord {
    pub fn new(name: &str, kind: &str, alias_revision: u64) -> Self {
        Self {
            schema_version: OWNER_RESOURCE_SCHEMA_VERSION,
            name: name.to_string(),
            kind: kind.to_string(),
            alias_revision,
            url: None,
            object: None,
        }
    }

    pub fn parse(key: &str, raw: &str) -> Result<Self, String> {
        const EXPECTED: &str = "an ObjectAliasRecord with schema_version 1";
        let alias: Self = parse_record(key, raw, EXPECTED)?;
        alias
            .validate()
            .map_err(|e| crate::completed_install::pre_release_data(key, e, EXPECTED))?;
        Ok(alias)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !crate::object_extensions::object_alias_name(&self.name) {
            return Err(format!("name '{}'", self.name));
        }
        match (self.kind.as_str(), &self.url, &self.object) {
            ("link", Some(_), None) | ("local", None, Some(_)) => Ok(()),
            ("disabled" | "default", None, None) => Ok(()),
            (kind, url, object) => Err(format!(
                "kind '{kind}' with url {url:?} and object {object:?}"
            )),
        }
    }

    /// The alias as the owner API returns it, without the storage marker.
    pub fn to_api_value(&self) -> serde_json::Value {
        let mut value = serde_json::to_value(self).unwrap_or_default();
        if let Some(map) = value.as_object_mut() {
            map.remove("schema_version");
        }
        value
    }
}

/// `services/control_panel/owner_operations/<digest>`: the claim of one owner resource action
/// under an idempotency key, made against the binding it names.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerOperation {
    pub schema_version: u32,
    pub slot: String,
    pub binding_revision: u64,
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actions: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<ResourceBindingUpstream>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_binding: Option<String>,
    /// The record references of the request, unwrapped for an `object` provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_params: Option<serde_json::Map<String, serde_json::Value>>,
    pub record_id: String,
    pub idempotency_key: String,
    pub input_digest: String,
    /// As the caller passed it; null when it passed none.
    pub alias_revision: serde_json::Value,
    /// As the caller passed it; null when it passed none.
    pub object: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epoch: Option<String>,
}

impl OwnerOperation {
    pub fn new(
        binding: ResourceBinding,
        record_id: String,
        idempotency_key: String,
        input_digest: String,
    ) -> Self {
        Self {
            schema_version: binding.schema_version,
            slot: binding.slot,
            binding_revision: binding.binding_revision,
            mode: binding.mode,
            actions: binding.actions,
            provider_ref: binding.provider_ref,
            upstream: binding.upstream,
            record_binding: binding.record_binding,
            provider_params: None,
            record_id,
            idempotency_key,
            input_digest,
            alias_revision: serde_json::Value::Null,
            object: serde_json::Value::Null,
            workspace_id: None,
            epoch: None,
        }
    }

    pub fn parse(key: &str, raw: &str) -> Result<Self, String> {
        const EXPECTED: &str = "an OwnerOperation with schema_version 1";
        let operation: Self = parse_record(key, raw, EXPECTED)?;
        ResourceBinding {
            schema_version: operation.schema_version,
            slot: operation.slot.clone(),
            binding_revision: operation.binding_revision,
            mode: operation.mode.clone(),
            actions: None,
            provider_ref: operation.provider_ref.clone(),
            upstream: operation.upstream.clone(),
            record_binding: None,
        }
        .validate()
        .map_err(|e| crate::completed_install::pre_release_data(key, e, EXPECTED))?;
        Ok(operation)
    }
}

/// `services/control_panel/owner_shares/<digest>`: whether an owner shares a slot with someone.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerShareRecord {
    pub schema_version: u32,
    /// The sharing owner's user id.
    pub owner: String,
    pub enabled: bool,
}

impl OwnerShareRecord {
    pub fn new(owner: &str, enabled: bool) -> Self {
        Self {
            schema_version: OWNER_RESOURCE_SCHEMA_VERSION,
            owner: owner.to_string(),
            enabled,
        }
    }

    pub fn parse(key: &str, raw: &str) -> Result<Self, String> {
        parse_record(key, raw, "an OwnerShareRecord with schema_version 1")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::completed_install::PRE_RELEASE_DATA_HINT;

    #[test]
    fn records_are_read_in_the_current_format_only() {
        let key = "users/alice/resource_bindings/todo";
        let mut binding = ResourceBinding::new("todo", "object", 2);
        binding.provider_ref = Some("https://one.invalid/todos".into());
        let raw = serde_json::to_string(&binding).unwrap();
        assert_eq!(ResourceBinding::parse(key, &raw).unwrap(), binding);
        for old in [
            r#"{"slot":"todo","mode":"default","binding_revision":0}"#,
            r#"{"schema_version":1,"slot":"todo","mode":"default","binding_revision":0,"receipt":{}}"#,
            r#"{"schema_version":1,"slot":"mail","mode":"default","binding_revision":0}"#,
            r#"{"schema_version":1,"slot":"todo","mode":"object","binding_revision":1}"#,
        ] {
            let err = ResourceBinding::parse(key, old).unwrap_err();
            assert!(
                err.contains(PRE_RELEASE_DATA_HINT) && err.contains(key),
                "{err}"
            );
        }

        let key = "users/alice/object_aliases/owner.cal";
        let mut alias = ObjectAliasRecord::new("owner.cal", "link", 2);
        alias.url = Some("obj://cal/calendars/alice".into());
        let raw = serde_json::to_string(&alias).unwrap();
        assert_eq!(ObjectAliasRecord::parse(key, &raw).unwrap(), alias);
        assert_eq!(
            alias.to_api_value(),
            serde_json::json!({"name":"owner.cal","kind":"link","alias_revision":2,"url":"obj://cal/calendars/alice"})
        );
        for old in [
            r#"{"name":"owner.cal","kind":"disabled","alias_revision":1}"#,
            r#"{"schema_version":1,"name":"owner.cal","kind":"link","alias_revision":1}"#,
        ] {
            let err = ObjectAliasRecord::parse(key, old).unwrap_err();
            assert!(err.contains(PRE_RELEASE_DATA_HINT), "{err}");
        }

        let key = "services/control_panel/owner_operations/x";
        let mut operation = OwnerOperation::new(
            ResourceBinding::new("calendar", "default", 0),
            "r1".into(),
            "friday".into(),
            "review".into(),
        );
        operation.workspace_id = Some("ws-a".into());
        let raw = serde_json::to_string(&operation).unwrap();
        assert!(raw.contains(r#""alias_revision":null"#), "{raw}");
        assert_eq!(OwnerOperation::parse(key, &raw).unwrap(), operation);
        let mut old: serde_json::Value = serde_json::from_str(&raw).unwrap();
        old["receipt"] = serde_json::json!({});
        let err = OwnerOperation::parse(key, &old.to_string()).unwrap_err();
        assert!(err.contains(PRE_RELEASE_DATA_HINT), "{err}");

        let share = OwnerShareRecord::new("alice", true);
        let raw = serde_json::to_string(&share).unwrap();
        assert_eq!(OwnerShareRecord::parse("s", &raw).unwrap(), share);
        let err = OwnerShareRecord::parse("s", r#"{"owner":"alice","enabled":true}"#).unwrap_err();
        assert!(err.contains(PRE_RELEASE_DATA_HINT), "{err}");
    }
}
