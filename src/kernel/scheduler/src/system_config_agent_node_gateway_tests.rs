use super::*;

const DOMAIN: &str = "home.example.com";
const SN_API: &str = "https://sn.devtests.org/kapi/sn";
const ACCESS_MODES: [&str; 4] = ["nat", "portmap", "wan_dyn", "wan"];

fn zone_document(sn: Option<&str>) -> ZoneDocument {
    let owner_key = serde_json::from_value(json!({
        "kty": "OKP", "crv": "Ed25519", "x": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
    }))
    .unwrap();
    let mut zone = ZoneDocument::new(
        name_lib::DID::new("web", DOMAIN),
        name_lib::DID::new("bns", "alice"),
        owner_key,
    );
    zone.hostname = DOMAIN.to_string();
    zone.sn = sn.map(str::to_string);
    zone
}

fn device_info(net_id: &str, ddns_sn_url: Option<&str>) -> DeviceInfo {
    let mut device = name_lib::DeviceDocument::new(
        "ood1",
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string(),
    );
    device.id = name_lib::DID::new("web", &format!("ood1.{DOMAIN}"));
    device.net_id = Some(net_id.to_string());
    device.ddns_sn_url = ddns_sn_url.map(str::to_string);
    if net_id == "wan" {
        device.ips = vec!["203.0.113.7".parse().unwrap()];
    }
    DeviceInfo::from_device_doc(&device)
}

fn input(
    sn: Option<&str>,
    ddns_sn_url: Option<&str>,
    net_id: &str,
    hosting: Option<&Value>,
) -> HashMap<String, String> {
    let zone = serde_json::to_string(&zone_document(sn)).unwrap();
    let mut input = HashMap::from([
        ("boot/config".to_string(), serde_json::to_string(&ZoneConfig::new(zone)).unwrap()),
        (
            "devices/ood1/info".to_string(),
            serde_json::to_string(&device_info(net_id, ddns_sn_url)).unwrap(),
        ),
        ("nodes/ood1/gateway_config".to_string(), "{}".to_string()),
    ]);
    if let Some(hosting) = hosting {
        input.insert(DOMAIN_HOSTING_KEY.to_string(), hosting.to_string());
    }
    input
}

async fn gateway_config(input: &HashMap<String, String>) -> Option<Value> {
    let nodes = HashSet::from(["ood1".to_string()]);
    let actions = update_node_gateway_config(&nodes, input).await.unwrap();
    actions.get("nodes/ood1/gateway_config").map(|action| match action {
        KVAction::Update(value) => serde_json::from_str(value).unwrap(),
        _ => panic!("unexpected action"),
    })
}

fn hosting(mode: &str, certificate: &str) -> Value {
    let mut hosting = json!({"schema_version": 1, "mode": mode, "certificate": certificate, "domain": DOMAIN});
    if mode == "dns_api" {
        hosting["provider"] = json!("cloudflare");
        hosting["credential_id"] = json!("home-example-com-1a2b3c4d");
    }
    hosting
}

fn assert_tls_and_report(config: &Value, case: &str) {
    let hosts = json!([format!("*.{DOMAIN}"), DOMAIN]);
    assert_eq!(config["stacks"]["zone_tls"]["bind"], "[::]:443", "{case}");
    assert_eq!(config["stacks"]["zone_tls"]["hosts"], hosts, "{case}");
    let paths = buckyos_api::device_identity_paths(&name_lib::DID::new(
        "web",
        &format!("ood1.{DOMAIN}"),
    ))
    .unwrap();
    assert_eq!(
        config["self_cert_report"],
        json!({
            "sn": SN_API,
            "key_path": paths.authentication_private_key.display().to_string(),
            "device_config_path": paths.did_json.display().to_string(),
            "hosts": hosts
        }),
        "{case}"
    );
}

fn assert_acme(config: &Value, provider: &str, case: &str) {
    let hosts = [format!("*.{DOMAIN}"), DOMAIN.to_string()].map(|host| {
        json!({"host": host, "challenge_type": "dns-01", "dns_provider": provider})
    });
    assert_eq!(config["acme"]["hosts"], json!(hosts), "{case}");
    let params = &config["acme"]["dns_providers"][provider];
    if provider == "sn-dns" {
        for key in ["sn", "key_path", "device_config_path"] {
            assert_eq!(params[key], config["self_cert_report"][key], "{case}");
        }
    } else {
        let path = buckyos_api::identity_roots()
            .unwrap()
            .security_root
            .join("dns_credentials/home-example-com-1a2b3c4d.json");
        assert_eq!(params, &json!({"credential_path": path.display().to_string()}), "{case}");
        assert!(path.is_absolute());
    }
    assert_eq!(config["acme"]["dns_providers"].as_object().unwrap().len(), 1, "{case}");
}

#[tokio::test]
async fn gateway_config_follows_domain_hosting_in_every_access_mode() {
    for net_id in ACCESS_MODES {
        let sn = Some("sn.devtests.org");
        let config = |hosting: Option<Value>| async move {
            gateway_config(&input(sn, Some(SN_API), net_id, hosting.as_ref())).await.unwrap()
        };

        let default_hostname = config(None).await;
        assert_tls_and_report(&default_hostname, net_id);
        assert_acme(&default_hostname, "sn-dns", net_id);
        assert!(default_hostname["acme"].get("issuer").is_none());

        for (mode, certificate, provider) in [
            ("sn", "acme", Some("sn-dns")),
            ("sn", "upload", None),
            ("dns_api", "acme", Some("dns-api")),
            ("dns_api", "upload", None),
            ("manual", "upload", None),
        ] {
            let case = format!("{mode} {certificate} {net_id}");
            let generated = config(Some(hosting(mode, certificate))).await;
            assert_tls_and_report(&generated, &case);
            match provider {
                Some(provider) => assert_acme(&generated, provider, &case),
                None => assert!(generated.get("acme").is_none(), "{case}"),
            }

            let staging = "https://acme-staging-v02.api.letsencrypt.org/directory";
            let mut with_issuer = hosting(mode, certificate);
            with_issuer["acme_issuer"] = json!(staging);
            let generated = config(Some(with_issuer)).await;
            match provider {
                Some(_) => assert_eq!(generated["acme"]["issuer"], staging, "{case}"),
                None => assert!(generated.get("acme").is_none(), "{case}"),
            }
        }
    }
}

#[tokio::test]
async fn a_zone_without_sn_has_tls_only_with_its_own_domain_hosting() {
    let none = gateway_config(&input(None, None, "wan", None)).await.unwrap();
    assert_eq!(none, json!({}));

    let dns_api = hosting("dns_api", "acme");
    let generated = gateway_config(&input(None, None, "wan", Some(&dns_api))).await.unwrap();
    assert!(generated["acme"]["dns_providers"].get("dns-api").is_some());
    assert!(generated["stacks"].get("zone_tls").is_some());
    assert!(generated.get("self_cert_report").is_none());

    let upload = hosting("manual", "upload");
    let generated = gateway_config(&input(None, None, "wan", Some(&upload))).await.unwrap();
    assert!(generated.get("acme").is_none());
    assert!(generated["stacks"].get("zone_tls").is_some());
    assert!(generated.get("self_cert_report").is_none());
}

#[tokio::test]
async fn the_sn_api_comes_from_the_zone_or_the_device() {
    for (sn, ddns) in [
        (Some("sn.devtests.org"), None),
        (None, Some(SN_API)),
        (Some("sn.devtests.org"), Some("https://other.example/kapi/sn")),
    ] {
        let config = gateway_config(&input(sn, ddns, "wan_dyn", None)).await.unwrap();
        assert_tls_and_report(&config, "sn api");
        assert_acme(&config, "sn-dns", "sn api");
    }
}

#[tokio::test]
async fn the_node_writes_domain_hosting_and_users_do_not() {
    let _rbac = super::RBAC_ENFORCER_TEST_LOCK.lock().await;
    let config = buckyos_api::build_current_rbac_config(Some(
        "g, ood1, ood\ng, alice, admin\ng, su_alice, su_admin\ng, bob, users\n\
             g, carol, limited\ng, app:notes.example.com, app\n\
             g, app:writer.example.com, agent_read_write",
    ));
    rbac::create_enforcer(&config.model, &config.policy).await.unwrap();
    let resource = format!("obj://config/{DOMAIN_HOSTING_KEY}");
    for (user, app, readable, writable) in [
        ("ood1", "system:node-daemon", true, true),
        ("ood1", "system:scheduler", true, true),
        ("ood1", "system:control-panel", true, true),
        ("alice", "system:control-panel", true, false),
        ("alice", "app:notes.example.com", false, false),
        ("bob", "system:control-panel", false, false),
        ("bob", "app:writer.example.com", false, false),
        ("carol", "system:control-panel", false, false),
    ] {
        for (action, expected) in
            [("read", readable), ("write", writable), ("create", writable), ("delete", writable)]
        {
            assert_eq!(
                rbac::enforce(user, app, &resource, action, None).await,
                expected,
                "{user} {app} {action}"
            );
        }
    }
}

#[tokio::test]
async fn changing_the_domain_hosting_makes_the_gateway_config_stale() {
    let nodes = ["ood1".to_string()];
    let sn = Some("sn.devtests.org");
    let mut current = input(sn, Some(SN_API), "nat", None);
    let stale = |input: &HashMap<String, String>| {
        !nodes_with_stale_gateway_config(nodes.iter(), input).unwrap().is_empty()
    };
    for next in [
        None,
        Some(hosting("sn", "acme")),
        Some(hosting("dns_api", "acme")),
        Some(hosting("dns_api", "upload")),
    ] {
        current.remove(DOMAIN_HOSTING_KEY);
        if let Some(next) = &next {
            current.insert(DOMAIN_HOSTING_KEY.to_string(), next.to_string());
        }
        // SN hosting generates what the default hostname has.
        assert_eq!(stale(&current), next != Some(hosting("sn", "acme")), "{next:?}");
        let mut generated = gateway_config(&current).await.unwrap();
        current.insert("nodes/ood1/gateway_config".to_string(), generated.to_string());
        assert!(!stale(&current), "{next:?}");
        generated["servers"] = json!({"uninstalled_web_app": {"type": "dir"}});
        current.insert("nodes/ood1/gateway_config".to_string(), generated.to_string());
        assert!(stale(&current), "{next:?}");
        current.insert(
            "nodes/ood1/gateway_config".to_string(),
            gateway_config(&current).await.unwrap().to_string(),
        );
    }

    let mut other_domain = hosting("dns_api", "acme");
    other_domain["domain"] = json!("other.example.com");
    for invalid in [json!({}), other_domain] {
        current.insert(DOMAIN_HOSTING_KEY.to_string(), invalid.to_string());
        assert!(!stale(&current));
        assert!(gateway_config(&current).await.is_none());
    }

    current.remove(DOMAIN_HOSTING_KEY);
    current.remove("nodes/ood1/gateway_config");
    assert!(!stale(&current));
}
