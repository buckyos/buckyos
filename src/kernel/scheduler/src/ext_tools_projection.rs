//! Extension packages: `system/ext_tools/desired/<id>` × each node's platform becomes `nodes/<node>/config.ext_tools`
//! (ExtTools TODO §3.3, decision 15). node_daemon converges on that and never reads the Zone-level keys.
//!
//! A desired record that does not read is no instruction to remove anything: each node keeps the entry it was given for
//! that id, so what is installed stays put, and control-panel's status shows the record's error.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use buckyos_api::{ext_tools_for_node, ExtToolsDesired, NodeExtTools, EXT_TOOLS_DESIRED_PREFIX};
use buckyos_kit::KVAction;
use log::*;
use name_lib::DeviceInfo;
use serde_json::Value;

use crate::executor_auth::node_ids;

/// The records that read, and the ids of those that do not.
fn desired_state(input: &HashMap<String, String>) -> (BTreeMap<String, ExtToolsDesired>, BTreeSet<String>) {
    let mut desired = BTreeMap::new();
    let mut broken = BTreeSet::new();
    for (key, raw) in input {
        let Some(id) = key.strip_prefix(EXT_TOOLS_DESIRED_PREFIX) else { continue };
        match ExtToolsDesired::parse(id, raw) {
            Ok(record) => {
                desired.insert(id.to_string(), record);
            }
            Err(err) => {
                warn!("ext_tools: its nodes keep what they have: {err}");
                broken.insert(id.to_string());
            }
        }
    }
    (desired, broken)
}

/// A node's `ext_tools` as last projected.
fn current(input: &HashMap<String, String>, node_id: &str) -> BTreeMap<String, Value> {
    input
        .get(&buckyos_api::node_config_key(node_id))
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .and_then(|config| config.get("ext_tools").cloned())
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub(crate) fn update_ext_tools_projection(input: &HashMap<String, String>) -> HashMap<String, KVAction> {
    let (desired, broken) = desired_state(input);
    let mut actions = HashMap::new();
    for node_id in node_ids(input) {
        let Some(info) = input.get(&format!("devices/{node_id}/info")).and_then(|raw| serde_json::from_str::<DeviceInfo>(raw).ok()) else {
            continue;
        };
        let current = current(input, &node_id);
        let mut next: BTreeMap<String, Value> = ext_tools_for_node(&desired, &info.os, &info.arch, info.device_doc.support_container)
            .into_iter()
            .map(|(id, entry): (String, NodeExtTools)| (id, serde_json::to_value(entry).unwrap_or(Value::Null)))
            .collect();
        for id in &broken {
            if let Some(kept) = current.get(id) {
                next.insert(id.clone(), kept.clone());
            }
        }
        if next != current {
            let value = serde_json::to_value(&next).unwrap_or(Value::Null);
            actions.insert(buckyos_api::node_config_key(&node_id), KVAction::SetByJsonPath(HashMap::from([("/ext_tools".to_string(), Some(value))])));
        }
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;
    use buckyos_api::ext_tools_desired_key;
    use name_lib::DeviceDocument;
    use serde_json::json;

    fn device(os: &str, arch: &str, containers: bool) -> String {
        let mut config = DeviceDocument::new("node1", "2bh0FYj-placeholder-x25519-public-key-000000".to_string());
        config.support_container = containers;
        let mut info = DeviceInfo::from_device_doc(&config);
        info.os = os.to_string();
        info.arch = arch.to_string();
        serde_json::to_string(&info).unwrap()
    }

    fn desired(version: &str, enabled: bool) -> String {
        serde_json::to_string(&ExtToolsDesired {
            schema: buckyos_api::EXT_TOOLS_DESIRED_SCHEMA.to_string(),
            app_id: "ext-core.buckyos.bns.did".to_string(),
            version: version.to_string(),
            pikg_digest: format!("sha256:{version}"),
            content_id: format!("file:{version}"),
            app_doc_object_id: format!("appdoc:{version}"),
            seed: false,
            enabled,
            platforms: vec!["linux-x86_64".to_string(), "darwin-arm64".to_string()],
            requires: vec![],
            by: "root".to_string(),
            at_ms: 1,
            previous: None,
            record: None,
        })
        .unwrap()
    }

    fn input() -> HashMap<String, String> {
        HashMap::from([
            ("nodes/node1/config".to_string(), json!({"node_id":"node1"}).to_string()),
            ("devices/node1/info".to_string(), device("linux", "amd64", true)),
        ])
    }

    fn projected(actions: &HashMap<String, KVAction>) -> Value {
        let KVAction::SetByJsonPath(paths) = &actions["nodes/node1/config"] else { panic!("{actions:?}") };
        paths["/ext_tools"].clone().unwrap()
    }

    #[test]
    fn the_desired_state_reaches_each_node_for_its_platform_and_only_when_it_changes() {
        let mut input = input();
        assert!(update_ext_tools_projection(&input).is_empty(), "nothing desired, nothing written");

        input.insert(ext_tools_desired_key("ext-core"), desired("1.0.0", true));
        let actions = update_ext_tools_projection(&input);
        let value = projected(&actions);
        assert_eq!(value["ext-core"]["version"], "1.0.0");
        assert_eq!(value["ext-core"]["payload"], "linux-x86_64");
        assert_eq!(value["ext-core"]["container_payload"], "linux-x86_64");

        input.insert("nodes/node1/config".to_string(), json!({"node_id":"node1", "ext_tools": value}).to_string());
        assert!(update_ext_tools_projection(&input).is_empty(), "already there: no write, no RBAC churn");

        input.insert(ext_tools_desired_key("ext-core"), desired("1.1.0", false));
        let value = projected(&update_ext_tools_projection(&input));
        assert_eq!(value["ext-core"]["version"], "1.1.0");
        assert_eq!(value["ext-core"]["enabled"], false);

        input.remove(&ext_tools_desired_key("ext-core"));
        assert_eq!(projected(&update_ext_tools_projection(&input)), json!({}));
    }

    #[test]
    fn a_record_that_does_not_read_leaves_each_node_what_it_had() {
        let mut input = input();
        input.insert(ext_tools_desired_key("ext-core"), desired("1.0.0", true));
        input.insert(ext_tools_desired_key("ext-fonts"), desired("1.0.0", true));
        let value = projected(&update_ext_tools_projection(&input));
        input.insert("nodes/node1/config".to_string(), json!({"node_id":"node1", "ext_tools": value.clone()}).to_string());

        input.insert(ext_tools_desired_key("ext-core"), "{\"version\": 1}".to_string());
        assert!(update_ext_tools_projection(&input).is_empty(), "the node keeps ext-core as it was told before");

        input.insert(ext_tools_desired_key("ext-fonts"), desired("1.1.0", true));
        let next = projected(&update_ext_tools_projection(&input));
        assert_eq!(next["ext-core"], value["ext-core"], "kept while the others move on");
        assert_eq!(next["ext-fonts"]["version"], "1.1.0");

        input.insert("nodes/node1/config".to_string(), json!({"node_id":"node1"}).to_string());
        let fresh = update_ext_tools_projection(&input);
        assert!(projected(&fresh).get("ext-core").is_none(), "a node that never had it is not given a guess");
    }

    #[test]
    fn a_node_learns_what_to_install_first_and_whose_package_it_is() {
        let mut input = input();
        let mut media: ExtToolsDesired = serde_json::from_str(&desired("1.0.0", true)).unwrap();
        media.requires = vec!["ext-core".to_string()];
        media.seed = true;
        input.insert(ext_tools_desired_key("ext-media"), serde_json::to_string(&media).unwrap());
        let value = projected(&update_ext_tools_projection(&input));
        assert_eq!(value["ext-media"]["requires"], json!(["ext-core"]));
        assert_eq!(value["ext-media"]["seed"], true);
        assert_eq!(value["ext-media"]["app_doc_object_id"], "appdoc:1.0.0");
    }

    #[test]
    fn a_platform_with_no_payload_is_unsupported_and_a_silent_node_waits() {
        let mut input = input();
        input.insert(ext_tools_desired_key("ext-core"), desired("1.0.0", true));
        input.insert("devices/node1/info".to_string(), device("windows", "amd64", false));
        let value = projected(&update_ext_tools_projection(&input));
        assert!(value["ext-core"].get("payload").is_none());
        assert!(value["ext-core"].get("container_payload").is_none());
        input.remove("devices/node1/info");
        assert!(update_ext_tools_projection(&input).is_empty());
    }

    #[test]
    fn executor_and_extension_writes_to_one_node_config_merge() {
        let mut merged = HashMap::from([("nodes/node1/config".to_string(), KVAction::SetByJsonPath(HashMap::from([("/executor".to_string(), Some(json!({})))])))]);
        let mut input = input();
        input.insert(ext_tools_desired_key("ext-core"), desired("1.0.0", true));
        buckyos_kit::extend_kv_action_map(&mut merged, &update_ext_tools_projection(&input));
        let KVAction::SetByJsonPath(paths) = &merged["nodes/node1/config"] else { panic!() };
        assert!(paths.contains_key("/executor") && paths.contains_key("/ext_tools"));
    }
}
