use std::path::Path;

use buckyos_api::{
    is_aiworkspace_host_label, zone_document_hostname, AppInstanceId, BuckyOSRuntimeType,
};
use name_lib::{DeviceDocument, ZoneDocument};
use serde_json::Value;
use url::Url;

pub(crate) fn trusted_gateway_host(target: &Url) -> Option<String> {
    let registry = buckyos_kit::get_buckyos_system_etc_dir().join("node_gateway_info.json");
    if let Some(runtime) = buckyos_api::get_buckyos_api_runtime()
        .ok()
        .filter(|rt| rt.runtime_type == BuckyOSRuntimeType::AppService)
    {
        let zone = runtime.get_zone_config()?.zone_document().ok()?;
        check_app_route(
            target,
            &zone,
            &runtime.device_config.as_ref()?.name,
            &registry,
        )?;
        return Some(runtime.get_local_gateway_host());
    }

    let (zone, host) = crate::zone::tool_gateway()?;
    let device: DeviceDocument =
        serde_json::from_str(&std::env::var("BUCKYOS_THIS_DEVICE").ok()?).ok()?;
    check_app_route(target, &zone, &device.name, &registry)?;
    Some(host)
}

fn check_app_route(target: &Url, zone: &ZoneDocument, device: &str, registry: &Path) -> Option<()> {
    let (label, suffix) = target.domain()?.split_once('.')?;
    if target.scheme() != "https"
        || target.port().is_some()
        || !target.username().is_empty()
        || target.password().is_some()
        || label.is_empty()
        || label.len() > 63
        || label.starts_with('-')
        || label.ends_with('-')
        || label == "public"
        || is_aiworkspace_host_label(label)
        || !label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || suffix.is_empty()
        || !suffix.eq_ignore_ascii_case(&zone_document_hostname(zone))
        || zone.get_default_zone_gateway().as_deref() != Some(device)
    {
        return None;
    }

    let info: Value = serde_json::from_slice(&std::fs::read(registry).ok()?).ok()?;
    let node = &info["node_info"];
    let app = info["app_info"].get(label)?;
    let instance = app["app_instance_id"]
        .as_str()?
        .parse::<AppInstanceId>()
        .ok()?;
    (node["this_node_id"] == device
        && node["this_zone_host"]
            .as_str()?
            .eq_ignore_ascii_case(suffix)
        && app.get("service_id").is_none()
        && app["app_id"] == instance.app_id().as_str()
        && app["app_owner_user_id"] == instance.owner_user_id()
        && app["app_instance_id"] == instance.to_string())
    .then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use name_lib::DID;
    use serde_json::json;

    fn zone() -> ZoneDocument {
        let key = serde_json::from_value(json!({
            "kty": "OKP", "crv": "Ed25519", "x": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
        }))
        .unwrap();
        let mut zone = ZoneDocument::new(
            DID::new("web", "test.example"),
            DID::new("bns", "alice"),
            key,
        );
        zone.hostname = "test.example.".into();
        zone.oods = vec!["ood1".parse().unwrap(), "ood2".parse().unwrap()];
        zone
    }

    fn registry() -> Value {
        json!({
            "node_info": {"this_node_id": "ood1", "this_zone_host": "test.example"},
            "app_info": {
                "game": {
                    "app_id": "gomoku.example.com",
                    "app_instance_id": "gomoku.example.com@alice",
                    "app_owner_user_id": "alice"
                },
                "sys": {"service_id": "control-panel"}
            }
        })
    }

    #[test]
    fn only_registered_https_app_hosts_on_the_default_gateway_qualify() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut info = registry();
        for alias in ["public", "aiws-123", "-game", "game-"] {
            info["app_info"][alias] = info["app_info"]["game"].clone();
        }
        std::fs::write(file.path(), info.to_string()).unwrap();
        let zone = zone();
        let eligible = |url: &str, device| {
            check_app_route(&url.parse().unwrap(), &zone, device, file.path()).is_some()
        };
        assert!(eligible("https://GAME.test.example:443/objects/3", "ood1"));
        assert!(!eligible("https://game.test.example", "ood2"));
        for url in [
            "http://game.test.example",
            "https://game.test.example:8443",
            "https://user@game.test.example",
            "https://test.example",
            "https://game.other.example",
            "https://game.extra.test.example",
            "https://game.test.example.outside",
            "https://unknown.test.example",
            "https://sys.test.example",
            "https://public.test.example",
            "https://aiws-123.test.example",
            "https://-game.test.example",
            "https://game-.test.example",
        ] {
            assert!(!eligible(url, "ood1"), "{url}");
        }
    }

    #[test]
    fn missing_changed_or_inconsistent_registration_disables_local_routing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("node_gateway_info.json");
        let target = Url::parse("https://game.test.example").unwrap();
        let zone = zone();
        let eligible = || check_app_route(&target, &zone, "ood1", &file).is_some();
        assert!(!eligible());
        std::fs::write(&file, registry().to_string()).unwrap();
        assert!(eligible());
        for field in [
            "/node_info/this_node_id",
            "/node_info/this_zone_host",
            "/app_info/game",
            "/app_info/game/app_instance_id",
            "/app_info/game/app_id",
            "/app_info/game/app_owner_user_id",
        ] {
            let mut info = registry();
            *info.pointer_mut(field).unwrap() = json!("other");
            std::fs::write(&file, info.to_string()).unwrap();
            assert!(!eligible(), "{field}");
        }
        std::fs::write(&file, "{").unwrap();
        assert!(!eligible());
    }
}
