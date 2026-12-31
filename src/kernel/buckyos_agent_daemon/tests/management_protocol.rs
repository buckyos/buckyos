use buckyos_api::{AgentDaemonServerMessage, ExecutorConfig, ExecutorProfile};
use serde_json::{json, Value};

fn message(kind: &str) -> Value {
    let mut message = json!({
        "type": kind,
        "generation": 1,
        "server_time_ms": 1000,
        "expires_at_ms": null,
        "config": {
            "enabled": true,
            "revision": "sha256:test",
            "generation": 1,
            "auth_valid_until_ms": 16000,
            "profiles": {
                "default": {
                    "workdir_roots": ["/work"],
                    "principals": ["did:unassigned"],
                    "env": {"LANG": "en_US.UTF-8"},
                    "ops": ["open_stream", "read"]
                },
                "other": {"workdir_roots": ["/data"], "ops": ["open_stream"]}
            }
        }
    });
    if kind == "welcome" {
        message["protocol_version"] = json!(1);
        message["executor_id"] = json!("test-executor");
        message["resume_token"] = json!("test-token");
        message["heartbeat_interval_ms"] = json!(5000);
        message["lease_timeout_ms"] = json!(15000);
    }
    message
}

#[test]
fn ver0_baseline_is_read_only_on_the_management_wire() {
    for kind in ["welcome", "snapshot"] {
        let mut wire = message(kind);
        let expected: ExecutorConfig = serde_json::from_value(wire["config"].clone()).unwrap();
        for baseline in ["standard", "extended"] {
            wire["config"]["profiles"]["default"]["baseline"] = json!(baseline);
            let decoded: AgentDaemonServerMessage =
                serde_json::from_str(&wire.to_string()).unwrap();
            let config = match &decoded {
                AgentDaemonServerMessage::Welcome { config, .. }
                | AgentDaemonServerMessage::Snapshot { config, .. } => config,
                _ => unreachable!(),
            };
            assert_eq!(config, &expected);
            let encoded = serde_json::to_value(&decoded).unwrap();
            assert_eq!(encoded["config"], serde_json::to_value(&expected).unwrap());
            assert!(serde_json::from_value::<ExecutorConfig>(wire["config"].clone()).is_err());
            let profile = wire["config"]["profiles"]["default"].clone();
            assert!(serde_json::from_value::<ExecutorProfile>(profile).is_err());
        }
    }
}

#[test]
fn management_config_still_rejects_invalid_and_duplicate_fields() {
    for kind in ["welcome", "snapshot"] {
        let mut wire = message(kind);
        let profile = &mut wire["config"]["profiles"]["default"];
        profile["baseline"] = json!("standard");
        let raw = wire.to_string();
        for fields in [
            r#""baseline":"unknown""#,
            r#""baseline":false"#,
            r#""baseline":"standard","unknown":true"#,
            r#""baseline":"standard","baseline":"extended""#,
            r#""baseline":"standard","ops":["exec"]"#,
        ] {
            let invalid = raw.replace(r#""baseline":"standard""#, fields);
            assert!(serde_json::from_str::<AgentDaemonServerMessage>(&invalid).is_err());
        }
        wire["config"]["baseline"] = json!("standard");
        assert!(serde_json::from_str::<AgentDaemonServerMessage>(&wire.to_string()).is_err());
    }
}

#[test]
fn profiles_that_name_aiws_jobs_are_read_without_them() {
    for kind in ["welcome", "snapshot"] {
        let mut wire = message(kind);
        let expected: ExecutorConfig = serde_json::from_value(wire["config"].clone()).unwrap();
        wire["config"]["profiles"]["default"]["ops"] = json!(["open_stream", "aiws_job", "read"]);
        assert_eq!(serde_json::from_value::<ExecutorConfig>(wire["config"].clone()).unwrap(), expected);
        let (AgentDaemonServerMessage::Welcome { config, .. } | AgentDaemonServerMessage::Snapshot { config, .. }) =
            serde_json::from_str(&wire.to_string()).unwrap()
        else {
            unreachable!()
        };
        assert_eq!(config, expected);
        wire["config"]["profiles"]["default"]["ops"] = json!(["open_stream", "job"]);
        assert!(serde_json::from_str::<AgentDaemonServerMessage>(&wire.to_string()).is_err());
    }
}
