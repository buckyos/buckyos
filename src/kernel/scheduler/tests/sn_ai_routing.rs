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

/// The managed instance of a Zone activated up to 0.7.1.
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
fn a_zone_activated_earlier_gets_the_new_instance_in_place_of_the_old_one() {
    let mut current = settings(vec![legacy_provider(true, "sn.buckyos.ai"), custom_provider()]);
    current["routing"] = json!({
        "provider_weights": {"sn-ai-provider-default": 2.5, "custom-provider": 1.0},
        "routing_commands": []
    });
    let next = reconcile(&current, "sn.buckyos.ai").expect("the old instance is replaced");

    assert_eq!(
        next["providers"],
        json!([managed_provider(true, "sn.buckyos.ai"), custom_provider()])
    );
    // The weight follows the instance, or saving weights in AI Center would
    // name a Provider that no longer exists.
    assert_eq!(
        next["routing"],
        json!({
            "provider_weights": {"sn-aicc-provider": 2.5, "custom-provider": 1.0},
            "routing_commands": []
        })
    );
    // Done once.
    assert!(reconcile(&next, "sn.buckyos.ai").is_none());
}

#[test]
fn an_old_instance_the_user_disabled_is_replaced_by_a_disabled_one() {
    let current = settings(vec![custom_provider(), legacy_provider(false, "sn.buckyos.ai")]);
    let next = reconcile(&current, "sn.buckyos.ai").expect("the old instance is replaced");

    assert_eq!(
        next,
        settings(vec![custom_provider(), managed_provider(false, "sn.buckyos.ai")])
    );
    assert!(reconcile(&next, "sn.buckyos.ai").is_none());
}

#[test]
fn an_old_instance_the_user_changed_is_left_alone() {
    let mut other_protocol = legacy_provider(true, "sn.buckyos.ai");
    other_protocol["provider_profile_id"] = json!("openai");
    let mut api_key = legacy_provider(true, "sn.buckyos.ai");
    api_key["auth"] = json!({"mode": "api_key"});
    api_key["credentials"] = json!({"api_key": {"inline_secret": "sk-user"}});
    let mut other_login = legacy_provider(true, "sn.buckyos.ai");
    other_login["auth"]["login_profile"] = json!("zone-aicc");

    for provider in [other_protocol, api_key, other_login] {
        let current = settings(vec![provider, custom_provider()]);
        assert!(reconcile(&current, "sn.buckyos.ai").is_none(), "{current}");
    }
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

#[test]
fn an_old_instance_next_to_a_new_one_is_dropped() {
    let mut current = settings(vec![
        legacy_provider(true, "sn.buckyos.ai"),
        managed_provider(false, "sn.buckyos.ai"),
    ]);
    current["routing"] = json!({
        "provider_weights": {"sn-ai-provider-default": 2.0, "sn-aicc-provider": 0.5}
    });
    let next = reconcile(&current, "sn.buckyos.ai").expect("the old instance is dropped");

    assert_eq!(
        next["providers"],
        json!([managed_provider(false, "sn.buckyos.ai")])
    );
    assert_eq!(
        next["routing"]["provider_weights"],
        json!({"sn-aicc-provider": 0.5})
    );
}
