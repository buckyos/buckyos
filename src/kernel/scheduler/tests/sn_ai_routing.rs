#![allow(dead_code, unused_imports, unused_must_use, unused_variables)]

#[path = "../src/system_config_builder.rs"]
mod system_config_builder;

use anyhow::anyhow;
use serde_json::{json, Value};
use system_config_builder::{derive_sn_ai_provider_endpoints, reconcile_managed_sn_ai_provider};

fn custom_provider() -> Value {
    json!({
        "provider_instance_name": "custom-provider",
        "provider_type": "cloud_api",
        "provider_profile_id": "openai",
        "protocol_adapter_id": "openai-responses",
        "provider_rules_id": "openai",
        "base_url": "https://custom.example/v1/",
        "enabled": true
    })
}

/// `sn-aicc-provider` as the scheduler writes it for the SN at `sn`.
fn managed_provider(enabled: bool, sn: &str) -> Value {
    json!({
        "provider_instance_name": "sn-aicc-provider",
        "provider_type": "cloud_api",
        "provider_profile_id": "zone-aicc",
        "base_url": format!("https://{sn}/kapi/aicc"),
        "credentials": {
            "session": {
                "runtime_ref": "runtime://zone-aicc-login"
            }
        },
        "auth": {
            "mode": "dynamic_login",
            "login_profile": "zone-aicc",
            "login_endpoint": format!("https://{sn}")
        },
        "enabled": enabled,
        "timeout_ms": 600000
    })
}

/// The managed instance of a Zone activated before `sn-aicc-provider`.
fn legacy_provider(enabled: bool, sn: &str) -> Value {
    json!({
        "provider_instance_name": "sn-ai-provider-default",
        "provider_type": "cloud_api",
        "provider_profile_id": "sn",
        "provider_rules_id": "sn",
        "base_url": format!("https://{sn}/api/v1/ai/"),
        "credentials": {
            "device_token_ref": {
                "runtime_ref": "runtime://device-jwt"
            }
        },
        "auth": {
            "mode": "dynamic_login",
            "login_profile": "device_jwt",
            "login_endpoint": format!("https://{sn}/api/user/login_by_device_token")
        },
        "account": "alice",
        "enabled": enabled,
        "timeout_ms": 600000
    })
}

fn settings(providers: Vec<Value>) -> Value {
    json!({ "providers": providers })
}

fn reconcile(current: &Value, zone_sn: &str) -> Option<Value> {
    let endpoints = derive_sn_ai_provider_endpoints(Some(zone_sn)).unwrap();
    reconcile_managed_sn_ai_provider(current, Ok(&endpoints)).unwrap()
}

#[test]
fn task009_derives_endpoints_from_bare_host_and_https_origin() {
    let bare = derive_sn_ai_provider_endpoints(Some(" sn.buckyos.io ")).unwrap();
    assert_eq!(bare.login_url, "https://sn.buckyos.io");
    assert_eq!(bare.base_url, "https://sn.buckyos.io/kapi/aicc");

    let origin = derive_sn_ai_provider_endpoints(Some("https://sn.example:8443/")).unwrap();
    assert_eq!(origin.login_url, "https://sn.example:8443");
    assert_eq!(origin.base_url, "https://sn.example:8443/kapi/aicc");
}

#[test]
fn task009_rejects_missing_or_unsafe_zone_sn_values() {
    for value in [
        None,
        Some(""),
        Some("   "),
        Some("http://sn.buckyos.io"),
        Some("https://user@sn.buckyos.io"),
        Some("https://sn.buckyos.io/path"),
        Some("https://sn.buckyos.io?region=us"),
        Some("https://sn.buckyos.io#fragment"),
    ] {
        assert!(
            derive_sn_ai_provider_endpoints(value).is_err(),
            "expected rejection for {value:?}"
        );
    }
}

#[test]
fn task009_patches_only_the_managed_sn_instance() {
    let current = settings(vec![custom_provider(), managed_provider(true, "sn.buckyos.ai")]);
    let next = reconcile(&current, "sn.buckyos.io").expect("managed URL should change");

    assert_eq!(
        next,
        settings(vec![custom_provider(), managed_provider(true, "sn.buckyos.io")])
    );
}

#[test]
fn task009_invalid_zone_preserves_activated_provider_for_retry() {
    let invalid = anyhow!("invalid ZoneDocument.sn");
    for provider in [
        managed_provider(true, "sn.buckyos.ai"),
        legacy_provider(true, "sn.buckyos.ai"),
    ] {
        let current = settings(vec![custom_provider(), provider]);
        assert!(reconcile_managed_sn_ai_provider(&current, Err(&invalid))
            .unwrap()
            .is_none());
    }
}

#[test]
fn task009_valid_zone_preserves_explicitly_disabled_provider() {
    let current = settings(vec![managed_provider(false, "sn.buckyos.ai")]);
    assert!(reconcile(&current, "sn.buckyos.io").is_none());
}

#[test]
fn task009_reconciliation_does_not_recreate_a_removed_managed_provider() {
    for current in [settings(vec![]), settings(vec![custom_provider()])] {
        assert!(reconcile(&current, "sn.buckyos.io").is_none());
    }
}

#[test]
fn task009_reconciliation_is_noop_when_managed_instance_is_current() {
    let current = settings(vec![custom_provider(), managed_provider(true, "sn.buckyos.io")]);
    assert!(reconcile(&current, "sn.buckyos.io").is_none());
}

#[test]
fn the_instance_of_a_zone_activated_earlier_is_left_alone() {
    for enabled in [true, false] {
        let mut current = settings(vec![legacy_provider(enabled, "sn.buckyos.ai"), custom_provider()]);
        current["routing"] = json!({
            "provider_weights": {"sn-ai-provider-default": 2.5, "custom-provider": 1.0}
        });
        assert!(reconcile(&current, "sn.buckyos.ai").is_none(), "{current}");
        assert!(reconcile(&current, "sn.buckyos.io").is_none(), "{current}");
    }

    // Next to a new instance, which still follows the Zone's SN.
    let current = settings(vec![
        legacy_provider(true, "sn.buckyos.ai"),
        managed_provider(true, "sn.buckyos.ai"),
    ]);
    assert!(reconcile(&current, "sn.buckyos.ai").is_none());
    assert_eq!(
        reconcile(&current, "sn.buckyos.io"),
        Some(settings(vec![
            legacy_provider(true, "sn.buckyos.ai"),
            managed_provider(true, "sn.buckyos.io"),
        ]))
    );
}

#[test]
fn a_new_instance_the_user_changed_is_left_alone() {
    let mut api_key = managed_provider(true, "sn.buckyos.ai");
    api_key["auth"] = json!({"mode": "api_key"});
    api_key["credentials"] = json!({"api_key": {"inline_secret": "bkai_user"}});
    let mut other_protocol = managed_provider(true, "sn.buckyos.ai");
    other_protocol["provider_profile_id"] = json!("openai");

    for provider in [api_key, other_protocol] {
        let current = settings(vec![provider]);
        assert!(reconcile(&current, "sn.buckyos.io").is_none(), "{current}");
    }
}
