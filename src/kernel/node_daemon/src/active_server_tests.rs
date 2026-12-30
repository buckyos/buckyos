use super::*;

#[test]
fn host_account_must_be_empty_or_offered_by_the_node() {
    let available = vec!["root".to_string(), "lzc".to_string()];
    validate_host_account("", &[]).unwrap();
    validate_host_account("lzc", &available).unwrap();
    validate_host_account("root", &available).unwrap();
    assert!(validate_host_account("daemon", &available).is_err());
    assert!(validate_host_account("root", &[]).is_err());
}

fn owner_document(mnemonic: &str) -> OwnerDocument {
    let owner_key = derive_bucky_key_from_mnemonic(mnemonic, None, 0).unwrap();
    let evm_key = derive_evm_key_from_mnemonic(mnemonic, None, 0).unwrap();
    let mut owner = OwnerDocument::new(
        DID::new("bns", "alice"),
        "alice".to_string(),
        "alice".to_string(),
        serde_json::from_value(owner_key.public_jwk).unwrap(),
    );
    owner.wallets.insert(
        "main".to_string(),
        OwnerWallet {
            wallet_type: "eth".to_string(),
            address: evm_key.address,
        },
    );
    owner
}

fn topology() -> GatewayTopology {
    GatewayTopology {
        net_id: "nat".to_string(),
        rtcp_port: DEFAULT_RTCP_PORT,
        support_container: true,
        public_ips: Vec::new(),
        sn_url: "https://sn.example.com/kapi/sn".to_string(),
    }
}

fn topology_of(net_id: &str, public_ips: &[&str]) -> GatewayTopology {
    GatewayTopology {
        net_id: net_id.to_string(),
        public_ips: public_ips.iter().map(|ip| ip.parse().unwrap()).collect(),
        ..topology()
    }
}

fn active_service_config() -> ActiveServiceConfig {
    ActiveServiceConfig {
        sn_base_host: "example.com".to_string(),
        http_schema: "https".to_string(),
        acme_issuer: None,
    }
}

fn active_server() -> ActiveServer {
    let config = active_service_config();
    let target = ActivationTarget::local(
        &config,
        identity_roots_for_buckyos_root(std::path::Path::new("/nonexistent")),
    );
    ActiveServer::new(
        config,
        Arc::new(crate::domain::testing::fake_service()),
        target,
    )
}

const MNEMONIC: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

async fn signed_documents(
    domain: Option<&str>,
    topology: GatewayTopology,
) -> (PreparedActiveDocuments, SignedActiveDocuments, String) {
    let owner = owner_document(MNEMONIC);
    let names = ActiveNameMapping::derive(
        &owner,
        domain.unwrap_or("alice.web3.example.com"),
        domain.is_some(),
    );
    let (device_private_key, device_public_key) = generate_ed25519_key_pair();
    let server = active_server();
    let prepared = server
        .prepare_active_documents(PrepareActiveDocumentsReq {
            owner_document: owner,
            names,
            topology,
            device_public_key,
        })
        .await
        .unwrap();
    validate_prepared_relationships(&prepared).unwrap();
    let signed = server
        .sign_web_active_documents(SignWebActiveDocumentsReq {
            mnemonic_words: MNEMONIC.split_whitespace().map(ToString::to_string).collect(),
            prepared: prepared.clone(),
        })
        .unwrap();
    verify_signed_documents(&prepared, &signed).unwrap();
    (prepared, signed, device_private_key)
}

fn commit_request(
    prepared: &PreparedActiveDocuments,
    signed: SignedActiveDocuments,
    device_private_key: &str,
    domain: Option<DomainCommitConfig>,
) -> CommitActiveReq {
    CommitActiveReq {
        owner_document: prepared.owner_document.clone(),
        prepared: prepared.clone(),
        signed_documents: signed,
        device_private_key: device_private_key.to_string(),
        system_settings: LocalSystemSettings {
            admin_password_hash: "required-admin-hash".to_string(),
            guest_access: false,
            friend_passcode: String::new(),
            enabled_features: json!({}),
            host_account: String::new(),
            locale: None,
        },
        sn: SnCommitConfig {
            sn_url: "https://sn.example.com/kapi/sn/".to_string(),
            bns_url: "https://bns.example.com/kapi/bns".to_string(),
            access_token: "secret-access-token".to_string(),
            relay_region: None,
        },
        domain,
        owner_mnemonic_words: None,
    }
}

fn sn_zone_info() -> SnZoneInfoResp {
    SnZoneInfoResp {
        code: 0,
        zone: "alice".to_string(),
        bns_name: "alice".to_string(),
        relay_sn: Some("relay.example.com".to_string()),
        self_cert: false,
        cert_checked_at: None,
        cert_expires_at: None,
        source_version: Some("v2".to_string()),
        updated_at: 1,
    }
}

#[tokio::test]
#[ignore = "cross-repository BNS/Relay integration fixture export"]
async fn export_node_active_authority_fixture() {
    let path = std::env::var("BUCKYOS_ACTIVE_FIXTURE").expect("fixture output path");
    let mnemonic = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    let owner = owner_document(mnemonic);
    let names = ActiveNameMapping::derive(&owner, "alice.web3.example.com", false);
    let (_, device_public_key) = generate_ed25519_key_pair();
    let server = active_server();
    let prepared = server
        .prepare_active_documents(PrepareActiveDocumentsReq {
            owner_document: owner,
            names,
            topology: topology(),
            device_public_key,
        })
        .await
        .unwrap();
    let signed = server
        .sign_web_active_documents(SignWebActiveDocumentsReq {
            mnemonic_words: mnemonic
                .split_whitespace()
                .map(ToString::to_string)
                .collect(),
            prepared: prepared.clone(),
        })
        .unwrap();
    verify_signed_documents(&prepared, &signed).unwrap();
    std::fs::write(
        path,
        serde_json::to_vec(&json!({
            "owner": prepared.owner_document,
            "zone_jwt": signed.zone_document_jwt,
            "device_jwt": signed.device_document_jwt,
            "device": prepared.device_document
        }))
        .unwrap(),
    )
    .unwrap();
}


struct PublishedDevice(std::sync::Mutex<Option<EncodedDocument>>);

#[async_trait]
impl name_client::Source for PublishedDevice {
    fn id(&self) -> String {
        "published-device".to_string()
    }

    async fn get_document(
        &self,
        _did: &DID,
        _doc_type: &DidDocType,
        _revision: &Revision,
        _opts: &ResolveOpts,
    ) -> name_client::SourceAnswer {
        let answer = name_client::SourceAnswer::new(SourceRef::provider(
            self.id(),
            name_client::SourceTier::Authority,
        ));
        match self.0.lock().unwrap().clone() {
            Some(document) => answer.with_body(document, name_client::Carrier::Body),
            None => answer,
        }
    }
}

#[tokio::test]
async fn the_published_bns_device_is_accepted_and_stale_ones_are_not() {
    use name_client::{CacheBackend, NameClientConfig};

    let owner = derive_bucky_key_from_mnemonic(MNEMONIC, None, 0).unwrap();
    let key = EncodingKey::from_ed_pem(owner.private_key_pem.as_bytes()).unwrap();
    let (_, public) = generate_ed25519_key_pair();
    let mut device = new_device_config_by_jwk_with_did(
        "ood1",
        serde_json::from_value(public).unwrap(),
        &DID::new("bns", "ood1.alice"),
    )
    .unwrap();
    device.owner = DID::new("bns", "alice");
    device.zone_did = Some(DID::new("bns", "alice"));
    let jwt = device.encode(Some(&key)).unwrap().to_string();
    let published = Arc::new(PublishedDevice(std::sync::Mutex::new(Some(
        EncodedDocument::Jwt(jwt.clone()),
    ))));
    let client = NameClient::new(NameClientConfig {
        cache_backend: CacheBackend::Memory,
        enable_zone_locker: false,
        ..Default::default()
    });
    client.set_method_authority("bns", published.clone());
    client.lock_document(
        DID::new("bns", "alice"),
        DidDocType::Owner,
        EncodedDocument::JsonLd(serde_json::to_value(owner_document(MNEMONIC)).unwrap()),
        name_client::LockOptions {
            scope: "test".to_string(),
            simulate_history: true,
            ..Default::default()
        },
    );
    let publish = |document: Option<EncodedDocument>| *published.0.lock().unwrap() = document;

    check_device_authority(&client, &device, &jwt).await.unwrap();
    publish(None);
    assert!(check_device_authority(&client, &device, &jwt).await.is_err());
    let json = device.encode(Some(&key)).unwrap().to_json_value().unwrap();
    publish(Some(EncodedDocument::JsonLd(json)));
    assert!(check_device_authority(&client, &device, &jwt).await.is_err());
    let mut replaced = device.clone();
    replaced.iat += 1;
    let replacement = replaced.encode(Some(&key)).unwrap().to_string();
    publish(Some(EncodedDocument::Jwt(replacement.clone())));
    assert!(check_device_authority(&client, &device, &jwt).await.is_err());
    check_device_authority(&client, &replaced, &replacement).await.unwrap();
    replaced.exp = buckyos_get_unix_timestamp() - 1;
    let expired = replaced.encode(Some(&key)).unwrap().to_string();
    publish(Some(EncodedDocument::Jwt(expired.clone())));
    assert!(check_device_authority(&client, &replaced, &expired).await.is_err());
}

#[test]
fn every_request_struct_has_strict_parsing() {
    assert!(GenerateWebOwnerMaterialReq::from_json(json!({})).is_ok());
    assert!(GenerateDeviceKeyPairReq::from_json(json!({})).is_ok());
    assert!(StartRegionProbeReq::from_json(json!({})).is_ok());
    assert!(StartRegionProbeReq::from_json(json!({"force": true})).is_ok());
    assert!(GetRegionProbeStatusReq::from_json(json!({})).is_ok());
    assert!(GenerateWebOwnerMaterialReq::from_json(json!({"extra": true})).is_err());
    assert!(StartRegionProbeReq::from_json(json!({"extra": true})).is_err());
    assert!(GetRegionProbeStatusReq::from_json(json!({"extra": true})).is_err());
    assert!(ListPublicAddressesReq::from_json(json!({})).is_ok());
    assert!(ListPublicAddressesReq::from_json(json!({"extra": true})).is_err());
    assert!(ListDnsProvidersReq::from_json(json!({})).is_ok());
    assert!(ListDnsProvidersReq::from_json(json!({"extra": true})).is_err());
    let words = json!({"mnemonic_words": ["abandon"]});
    assert!(DeriveWebOwnerMaterialReq::from_json(words).is_ok());
    assert!(DeriveWebOwnerMaterialReq::from_json(json!({})).is_err());
    assert!(LoadOwnerDocumentReq::from_json(json!({"owner_name": "alice"})).is_ok());
    assert!(LoadOwnerDocumentReq::from_json(json!({})).is_err());
    let setup = json!({"domain": "home.example.org", "mode": "dns_api", "certificate": "acme",
        "net_id": "nat", "public_ips": [], "owner_name": "alice"});
    fn accepts<T>(
        parse: impl Fn(Value) -> Result<T, RPCErrors>,
        value: Value,
    ) {
        assert!(parse(value.clone()).is_ok(), "{value}");
        let mut extra = value.clone();
        extra["extra"] = json!(true);
        assert!(parse(extra).is_err(), "{value}");
        assert!(parse(json!({})).is_err(), "{value}");
    }
    accepts(
        InspectDomainReq::from_json,
        json!({"domain": "home.example.org", "net_id": "wan", "owner_name": "alice"}),
    );
    accepts(PlanDomainRecordsReq::from_json, json!({"setup": setup}));
    accepts(
        ApplyDomainRecordsReq::from_json,
        json!({"setup": setup, "provider": "cloudflare", "fields": {"api_token": "x"}, "confirm": []}),
    );
    accepts(
        ApplyDomainRecordsReq::from_json,
        json!({"setup": setup, "credential_id": "x", "confirm": ["home.example.org"]}),
    );
    accepts(
        CheckDomainRecordsReq::from_json,
        json!({"setup": setup, "access_token": "t", "credential_id": "c", "certificate_id": null}),
    );
    accepts(
        InspectCertificateReq::from_json,
        json!({"domain": "home.example.org", "files": ["YQ=="]}),
    );
    accepts(
        |value| parse_params::<DomainCommitConfig>(value, "DomainCommitConfig"),
        json!({"setup": setup, "credential_id": "c", "accept_warnings": false}),
    );
    for error in [
        DeriveWebOwnerMaterialReq::from_json(json!({"mnemonic_words": "secret words"})).err(),
        ApplyDomainRecordsReq::from_json(
            json!({"setup": setup, "provider": "x", "fields": "secret words", "confirm": []}),
        )
        .err(),
        InspectCertificateReq::from_json(json!({"domain": "x", "files": "secret words"})).err(),
    ] {
        let error = error.unwrap().to_string();
        assert!(!error.contains("secret"), "{error}");
    }
    let mut bad_setup = setup.clone();
    bad_setup["token"] = json!("x");
    assert!(PlanDomainRecordsReq::from_json(json!({"setup": bad_setup})).is_err());
    assert!(serde_json::from_value::<LocalSystemSettings>(
        json!({"admin_password_hash": "x", "ai_provider_config": {}})
    )
    .is_err());
    assert!(serde_json::from_value::<GatewayTopology>(
        json!({"net_id": "nat", "uses_sn_relay": true, "public_ips": [], "sn_url": "https://sn.example.com/kapi/sn"})
    )
    .is_err());
    assert!(PrepareActiveDocumentsReq::from_json(json!({})).is_err());
    assert!(AssembleZoneDocumentReq::from_json(json!({})).is_err());
    assert!(SignWebActiveDocumentsReq::from_json(json!({})).is_err());
    assert!(CommitActiveReq::from_json(json!({})).is_err());
}

#[test]
fn active_name_mapping_has_unambiguous_default_and_custom_domain_values() {
    let mnemonic = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    let owner = owner_document(mnemonic);
    let default = ActiveNameMapping::derive(&owner, "alice.web3.example.com", false);
    assert_eq!(default.owner_name, "alice");
    assert_eq!(default.owner_did.to_string(), "did:bns:alice");
    assert_eq!(default.zone_did.to_string(), "did:bns:alice");
    assert_eq!(default.bns_publish_name, "alice");

    let custom = ActiveNameMapping::derive(&owner, "home.example.com", true);
    assert_eq!(custom.owner_did.to_string(), "did:bns:alice");
    assert_eq!(custom.zone_did.to_string(), "did:web:home.example.com");
    assert_eq!(custom.bns_publish_name, "alice");
}

#[test]
fn activation_explicitly_binds_same_name_default_zone_as_v2() {
    let mnemonic = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    let owner = owner_document(mnemonic);
    let (effective, needs_publish) =
        prepare_owner_binding_for_activation(&owner, &owner, &owner.id, owner.iat).unwrap();

    assert!(needs_publish);
    let value = serde_json::to_value(&effective).unwrap();
    assert_eq!(value["zone_binding_model_version"], json!(2));
    assert_eq!(value["binded_zone_list"], json!(["did:bns:alice"]));
    assert!(value["service"].as_array().unwrap().iter().any(|service| {
        service["id"] == "did:bns:alice#lastDoc"
            && service["serviceEndpoint"] == "https://alice.bns.did/resolve/did:bns:alice"
    }));
}

#[test]
fn activation_promotes_selected_zone_without_losing_other_zones() {
    let mnemonic = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    let mut owner = owner_document(mnemonic);
    let first = DID::new("web", "first.example.com");
    let selected = DID::new("web", "selected.example.com");
    owner.set_default_zone_did(first.clone());
    owner.set_default_zone_did(selected.clone());
    owner.set_default_zone_did(first);

    let (effective, needs_publish) =
        prepare_owner_binding_for_activation(&owner, &owner, &selected, owner.iat).unwrap();
    assert!(needs_publish);
    assert_eq!(
        effective
            .binded_zone_list
            .iter()
            .map(DID::to_string)
            .collect::<Vec<_>>(),
        vec![
            "did:web:selected.example.com".to_string(),
            "did:web:first.example.com".to_string(),
        ]
    );

    let (unchanged, needs_publish) = prepare_owner_binding_for_activation(
        &effective, &effective, &selected, effective.iat + 60,
    ).unwrap();
    assert!(!needs_publish);
    assert_eq!(unchanged, effective);
}

#[test]
fn activation_rebind_uses_projected_owner_instead_of_stale_input() {
    let mnemonic = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    let mut projected = owner_document(mnemonic);
    let activation_iat = buckyos_get_unix_timestamp();
    projected.iat = activation_iat + 60;
    let mut stale = projected.clone();
    stale.set_default_zone_did(stale.id.clone());
    projected.set_default_zone_did(DID::new("web", "other.example.com"));
    projected.display_name = "Updated remote profile".to_string();
    let (effective, needs_publish) =
        prepare_owner_binding_for_activation(&stale, &projected, &stale.id, activation_iat).unwrap();
    assert!(needs_publish);
    assert_eq!(effective.display_name, projected.display_name);
    assert_eq!(effective.iat, projected.iat + 1);
    let (retry, _) = prepare_owner_binding_for_activation(
        &stale, &projected, &stale.id, activation_iat,
    ).unwrap();
    assert_eq!(retry, effective);
    assert_eq!(
        effective.binded_zone_list,
        vec![stale.id.clone(), DID::new("web", "other.example.com")]
    );
    let (unchanged, needs_publish) =
        prepare_owner_binding_for_activation(&stale, &effective, &stale.id, activation_iat).unwrap();
    assert!(!needs_publish);
    assert_eq!(unchanged, effective);

    let mut unbound = owner_document(mnemonic);
    unbound.iat = activation_iat - 100;
    let (rebound, needs_publish) =
        prepare_owner_binding_for_activation(&stale, &unbound, &stale.id, activation_iat).unwrap();
    assert!(needs_publish);
    assert_eq!(rebound.binded_zone_list, vec![stale.id.clone()]);
    assert!(rebound.iat > unbound.iat);
    assert_eq!(rebound.iat, activation_iat);
    projected.id = DID::new("bns", "other");
    assert!(prepare_owner_binding_for_activation(&stale, &projected, &stale.id, activation_iat).is_err());
}

#[test]
fn owner_publish_request_id_is_stable_per_attempt_but_fresh_for_rebind() {
    let owner = br#"{"id":"did:bns:alice","binded_zone_list":["did:bns:alice"]}"#;
    let first_attempt =
        content_request_id_with_context("owner", "alice", owner, b"first-zone-document-jwt");
    let first_retry =
        content_request_id_with_context("owner", "alice", owner, b"first-zone-document-jwt");
    let rebind_attempt =
        content_request_id_with_context("owner", "alice", owner, b"second-zone-document-jwt");

    assert_eq!(first_attempt, first_retry);
    assert_ne!(first_attempt, rebind_attempt);
}

#[tokio::test]
async fn web_signing_round_trip_builds_four_verified_documents() {
    let mnemonic = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    let owner = owner_document(mnemonic);
    let names = ActiveNameMapping::derive(&owner, "alice.web3.example.com", false);
    let (_, device_public_key) = generate_ed25519_key_pair();
    let server = active_server();
    let prepared = server
        .prepare_active_documents(PrepareActiveDocumentsReq {
            owner_document: owner,
            names,
            topology: topology(),
            device_public_key,
        })
        .await
        .unwrap();
    let boot_document = serde_json::to_value(&prepared.boot_document).unwrap();
    assert!(boot_document.get("owner").is_none());
    assert!(boot_document.get("owner_key").is_none());
    let boot_iat = boot_document.get("iat").unwrap().as_u64().unwrap();
    let device_mini_iat = serde_json::to_value(&prepared.device_mini_document)
        .unwrap()
        .get("iat")
        .unwrap()
        .as_u64()
        .unwrap();
    assert_eq!(device_mini_iat, boot_iat + 1);
    assert_eq!(prepared.device_document.iat, device_mini_iat + 1);
    let signed = server
        .sign_web_active_documents(SignWebActiveDocumentsReq {
            mnemonic_words: mnemonic
                .split_whitespace()
                .map(ToString::to_string)
                .collect(),
            prepared: prepared.clone(),
        })
        .unwrap();
    verify_signed_documents(&prepared, &signed).unwrap();
    assert_eq!(signed.zone_document.owner, prepared.names.owner_did);
    assert_eq!(signed.zone_document.iat, prepared.device_document.iat + 1);
    assert_eq!(signed.zone_document.boot_jwt, signed.boot_document_jwt);
    assert_eq!(
        signed.zone_document.devices.get("ood1"),
        Some(&signed.device_document)
    );
    assert!(signed
        .zone_document
        .devices
        .get("ood1")
        .unwrap()
        .device_mini_document_jwt
        .is_none());
    assert_eq!(
        signed.zone_document.mini_device_jwts.get("ood1"),
        Some(&signed.device_mini_document_jwt)
    );
    assert!(signed.zone_document_jwt.len() < MAX_INLINE_DOCUMENT);

    let mut commit_req =
        commit_request(&prepared, signed, "not-persisted-in-start-config", None);
    validate_commit_endpoints(&commit_req, &active_service_config()).unwrap();
    commit_req.sn.sn_url = "https://sn.other.example/kapi/sn".to_string();
    assert!(
        validate_commit_endpoints(&commit_req, &active_service_config())
            .unwrap_err()
            .to_string()
            .contains("SN endpoint mismatch")
    );
    commit_req.sn.sn_url = "https://sn.example.com/kapi/sn".to_string();
    commit_req.prepared.names.access_hostname = "other.example.com".to_string();
    assert!(
        validate_commit_endpoints(&commit_req, &active_service_config())
            .unwrap_err()
            .to_string()
            .contains("default access hostname mismatch")
    );
    commit_req.prepared.names.access_hostname = "alice.web3.example.com".to_string();
    let config = build_start_config(&commit_req, &prepared.owner_document, None);
    buckyos_api::validate_start_config_schema(&config).unwrap();
    let config_text = serde_json::to_string(&config).unwrap();
    for forbidden in [
        "mnemonic_words",
        "device_private_key",
        "secret-access-token",
        "pwd_hash",
    ] {
        assert!(!config_text.contains(forbidden));
    }
    for removed in ["owner_telegram_account_id", "ai_provider_config", "domain_hosting"] {
        assert!(config.get(removed).is_none(), "{removed}");
    }

    let mut zone_info = sn_zone_info();
    validate_sn_zone_info(&commit_req, &zone_info).unwrap();
    zone_info.relay_sn = None;
    validate_sn_zone_info(&commit_req, &zone_info).unwrap();
    zone_info.relay_sn = Some("relay.example.com".to_string());
    zone_info.zone = "bob".to_string();
    assert!(validate_sn_zone_info(&commit_req, &zone_info)
        .unwrap_err()
        .to_string()
        .contains("SN zone mismatch"));
}

#[tokio::test]
async fn prepared_documents_cannot_change_after_signing() {
    let mnemonic = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    let owner = owner_document(mnemonic);
    let names = ActiveNameMapping::derive(&owner, "alice.web3.example.com", false);
    let (_, device_public_key) = generate_ed25519_key_pair();
    let server = active_server();
    let mut prepared = server
        .prepare_active_documents(PrepareActiveDocumentsReq {
            owner_document: owner,
            names,
            topology: topology(),
            device_public_key,
        })
        .await
        .unwrap();
    validate_prepared_relationships(&prepared).unwrap();
    let device_mini_iat = extra_document_iat(
        "DeviceMiniDocument",
        &prepared.device_mini_document.extra_info,
    )
    .unwrap();
    prepared
        .device_mini_document
        .extra_info
        .insert("iat".to_string(), json!(prepared.device_document.iat));
    assert!(validate_prepared_relationships(&prepared).is_err());
    prepared
        .device_mini_document
        .extra_info
        .insert("iat".to_string(), json!(device_mini_iat));
    prepared.device_document.device_mini_document_jwt = Some("mini.jwt.value".to_string());
    assert!(validate_prepared_relationships(&prepared).is_err());
    prepared.device_document.device_mini_document_jwt = None;
    prepared.topology.net_id = "wan".to_string();
    assert!(validate_prepared_relationships(&prepared).is_err());
}

#[tokio::test]
async fn tampered_nested_jwt_is_rejected() {
    let mnemonic = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    let owner = owner_document(mnemonic);
    let names = ActiveNameMapping::derive(&owner, "alice.web3.example.com", false);
    let (_, device_public_key) = generate_ed25519_key_pair();
    let server = active_server();
    let prepared = server
        .prepare_active_documents(PrepareActiveDocumentsReq {
            owner_document: owner,
            names,
            topology: topology(),
            device_public_key,
        })
        .await
        .unwrap();
    let mut signed = server
        .sign_web_active_documents(SignWebActiveDocumentsReq {
            mnemonic_words: mnemonic
                .split_whitespace()
                .map(ToString::to_string)
                .collect(),
            prepared: prepared.clone(),
        })
        .unwrap();
    signed.device_mini_document_jwt.push('x');
    assert!(verify_signed_documents(&prepared, &signed).is_err());
}

#[test]
fn owner_document_rejects_sensitive_fields_and_wrong_evm_wallet() {
    let mnemonic = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    let mut owner = owner_document(mnemonic);
    owner
        .extra_info
        .insert("email".to_string(), json!("alice@example.com"));
    assert!(validate_owner_document(&owner).is_err());
    owner.extra_info.clear();
    owner.wallets.get_mut("main").unwrap().address = "0x1234".to_string();
    assert!(validate_owner_document(&owner).is_err());
}

#[test]
fn a_product_without_containers_activates_only_without_them() {
    let lite = ProductProfile::parse(include_str!("../../../product/lite.json")).unwrap();
    let mut topology = GatewayTopology {
        net_id: "nat".to_string(),
        rtcp_port: 2980,
        support_container: true,
        public_ips: Vec::new(),
        sn_url: "https://sn.buckyos.ai/kapi/sn".to_string(),
    };
    assert!(validate_topology_for_product(&topology, &lite).is_err());
    assert!(validate_topology_for_product(&topology, &ProductProfile::full()).is_ok());
    topology.support_container = false;
    assert!(validate_topology_for_product(&topology, &lite).is_ok());
}

/// What the SN answers for the Zone, by the rules of cyfs-sn
/// `sn_resolver.rs`: `find_gateway_ips` (Zone document path
/// `gateway_ips`) first, then the reported address when
/// `device_document_network_type` (mini JWT payload path `net_id`) is
/// `wan_dyn` or `portmap`, the relay otherwise.
fn sn_answers(signed: &SignedActiveDocuments) -> String {
    let payload = |jwt: &str| {
        EncodedDocument::Jwt(jwt.to_string())
            .to_json_value()
            .unwrap()
    };
    let zone = payload(&signed.zone_document_jwt);
    let gateway_ips = zone["gateway_ips"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|ip| ip.as_str().unwrap().parse::<IpAddr>().unwrap())
        .collect::<Vec<_>>();
    for other in ["gateway", "addresses"] {
        assert!(zone.get(other).is_none());
    }
    if let Some(ip) = gateway_ips.iter().find(|ip| ip.is_ipv4()) {
        return ip.to_string();
    }
    let mini = payload(zone["mini_device_jwts"]["ood1"].as_str().unwrap());
    match mini.get("net_id").and_then(Value::as_str) {
        Some("wan_dyn" | "portmap") => "reported".to_string(),
        _ => "relay".to_string(),
    }
}

#[tokio::test]
async fn every_access_method_publishes_what_the_sn_answers_from() {
    for domain in [None, Some("home.example.org")] {
        for (net_id, ips, answer) in [
            ("nat", &[][..], "relay"),
            ("portmap", &[], "relay"),
            ("wan_dyn", &[], "reported"),
            ("wan", &["203.0.113.7"], "203.0.113.7"),
            ("wan", &["203.0.113.7", "2001:db8::7"], "203.0.113.7"),
        ] {
            let topology = topology_of(net_id, ips);
            validate_topology(&topology).unwrap();
            let (prepared, signed, _) = signed_documents(domain, topology.clone()).await;
            assert_eq!(sn_answers(&signed), answer, "{domain:?} {net_id}");
            assert_eq!(signed.zone_document.sn.as_deref(), Some("sn.example.com"));
            assert_eq!(signed.boot_document.sn.as_deref(), Some("sn.example.com"));
            assert_eq!(
                signed.device_document.ddns_sn_url.as_deref(),
                Some("https://sn.example.com/kapi/sn")
            );
            assert_eq!(signed.device_document.ips, topology.public_ips);
            assert_eq!(signed.device_document.net_id.as_deref(), Some(net_id));
            assert_eq!(
                crate::sn_zone_info::device_requires_sn_keep_tunnel(&signed.device_document),
                net_id != "wan",
            );
            assert_eq!(
                signed.zone_document.extra_info.contains_key("gateway_ips"),
                net_id == "wan"
            );
            assert_eq!(
                prepared.device_mini_document.extra_info.get("net_id"),
                (net_id == "wan_dyn").then(|| json!("wan_dyn")).as_ref()
            );
        }
    }
}

#[tokio::test]
async fn the_zone_document_stays_inline_with_gateway_addresses() {
    let long = format!("{}.{}.example.org", "a".repeat(40), "b".repeat(40));
    let (_, signed, _) = signed_documents(
        Some(long.as_str()),
        topology_of("wan", &["203.0.113.107", "2001:db8:1111:2222:3333:4444:5555:6666"]),
    )
    .await;
    assert!(
        signed.zone_document_jwt.len() < MAX_INLINE_DOCUMENT,
        "{}",
        signed.zone_document_jwt.len()
    );
}

#[test]
fn public_ips_belong_to_wan() {
    for bad in [
        topology_of("wan", &[]),
        topology_of("wan", &["2001:db8::7"]),
        topology_of("wan", &["203.0.113.7", "203.0.113.8"]),
        topology_of("nat", &["203.0.113.7"]),
        topology_of("wan_dyn", &["203.0.113.7"]),
    ] {
        assert!(validate_topology(&bad).is_err(), "{bad:?}");
    }
}

#[test]
fn only_global_addresses_are_offered() {
    for ip in ["8.8.8.8", "1.1.1.1", "2606:4700::1111"] {
        assert!(is_public_address(&ip.parse().unwrap()), "{ip}");
    }
    for ip in [
        "10.0.0.1", "192.168.1.2", "172.16.0.1", "100.64.0.1", "127.0.0.1", "169.254.1.1",
        "198.18.0.1", "203.0.113.7", "0.0.0.0", "240.0.0.1", "::1", "fe80::1", "fd00::1",
        "2001:db8::1",
    ] {
        assert!(!is_public_address(&ip.parse().unwrap()), "{ip}");
    }
}

#[test]
fn owner_material_is_derived_again_from_the_mnemonic() {
    let server = active_server();
    let first = server
        .derive_web_owner_material(DeriveWebOwnerMaterialReq {
            mnemonic_words: MNEMONIC.split(' ').map(ToString::to_string).collect(),
        })
        .unwrap();
    let expected = derive_bucky_key_from_mnemonic(MNEMONIC, None, 0).unwrap();
    assert_eq!(first.owner_public_jwk, expected.public_jwk);
    assert_eq!(first.mnemonic_words.len(), 12);
    let error = server
        .derive_web_owner_material(DeriveWebOwnerMaterialReq {
            mnemonic_words: vec!["not".to_string(), "a-mnemonic".to_string()],
        })
        .unwrap_err()
        .to_string();
    assert!(error.contains("[active:mnemonic_invalid]"), "{error}");
    assert!(!error.contains("a-mnemonic"), "{error}");
}

fn domain_setup(domain: &str, mode: &str, certificate: &str) -> DomainSetup {
    serde_json::from_value(json!({
        "domain": domain, "mode": mode, "certificate": certificate,
        "net_id": "nat", "public_ips": [], "owner_name": "alice"
    }))
    .unwrap()
}

#[tokio::test]
async fn the_domain_setup_must_match_the_documents() {
    let (prepared, signed, key) = signed_documents(Some("home.example.org"), topology()).await;
    let config = |setup: DomainSetup| {
        Some(DomainCommitConfig {
            setup,
            credential_id: None,
            certificate_id: None,
            accept_warnings: false,
        })
    };
    let good = domain_setup("home.example.org", "sn", "acme");
    let request = |domain| commit_request(&prepared, signed.clone(), &key, domain);
    validate_commit_request(&request(config(good.clone())), &active_service_config()).unwrap();
    let mut other_net = good.clone();
    other_net.net_id = NetId::WanDyn;
    let mut other_owner = good.clone();
    other_owner.owner_name = "bob".to_string();
    for domain in [
        None,
        config(domain_setup("other.example.org", "sn", "acme")),
        config(other_net),
        config(other_owner),
    ] {
        assert!(validate_commit_request(&request(domain), &active_service_config()).is_err());
    }

    let (prepared, signed, key) = signed_documents(None, topology()).await;
    let mut request = commit_request(&prepared, signed, &key, None);
    validate_commit_request(&request, &active_service_config()).unwrap();
    request.domain = config(good);
    assert!(validate_commit_request(&request, &active_service_config()).is_err());
}

#[tokio::test]
async fn a_relay_region_is_a_region_id() {
    let (prepared, signed, key) = signed_documents(None, topology()).await;
    let mut request = commit_request(&prepared, signed, &key, None);
    request.sn.relay_region = Some("us-west".to_string());
    validate_commit_request(&request, &active_service_config()).unwrap();
    for invalid in ["", "US", "us west", "../us"] {
        request.sn.relay_region = Some(invalid.to_string());
        assert!(
            validate_commit_request(&request, &active_service_config()).is_err(),
            "{invalid}"
        );
    }
}

use crate::domain::testing::{FakeCertificates, TEST_TOKEN};

fn commit_of(mode: &str, certificate: &str, credential_id: Option<&str>) -> DomainCommit {
    let credential = credential_id.map(|_| {
        credential_of(
            "cloudflare".to_string(),
            BTreeMap::from([("api_token".to_string(), TEST_TOKEN.to_string())]),
            None,
        )
    });
    DomainCommit {
        hosting: serde_json::from_value(json!({
            "schema_version": 1, "mode": mode, "certificate": certificate, "domain": "home.example.org",
            "provider": credential.as_ref().map(|c| c.provider.clone()),
            "credential_id": credential_id
        }))
        .unwrap(),
        credential,
        certificates: None,
    }
}

fn activation_paths(root: &std::path::Path) -> ActivationPaths {
    ActivationPaths {
        etc_dir: root.join("etc"),
        roots: identity_roots_for_buckyos_root(root),
    }
}

#[tokio::test]
async fn owner_mnemonic_is_stored_only_on_request() {
    let (prepared, signed, key) = signed_documents(None, topology()).await;
    let words = |text: &str| text.split_whitespace().map(ToString::to_string).collect::<Vec<_>>();
    let mut request = commit_request(&prepared, signed, &key, None);
    let store = |request: &CommitActiveReq| {
        let root = tempfile::tempdir().unwrap();
        let paths = activation_paths(root.path());
        std::fs::create_dir_all(&paths.etc_dir).unwrap();
        persist_activation(
            &paths,
            &FakeCertificates::default(),
            request,
            &prepared.owner_document,
            &sn_zone_info(),
            None,
        )
        .unwrap();
        let path = paths.roots.security_root.join(START_CONFIG_FILE);
        #[cfg(unix)]
        if request.owner_mnemonic_words.is_some() {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("PRIVATE KEY"));
        serde_json::from_str::<Value>(&text).unwrap()
    };

    validate_commit_request(&request, &active_service_config()).unwrap();
    let mut plain = store(&request);
    assert!(!plain.to_string().contains("abandon"));

    request.owner_mnemonic_words = Some(words(MNEMONIC));
    validate_commit_request(&request, &active_service_config()).unwrap();
    assert!(!format!("{request:?}").contains("abandon"));
    let stored = store(&request);
    buckyos_api::validate_start_config_schema(&stored).unwrap();
    plain[START_CONFIG_OWNER_MNEMONIC] = json!(words(MNEMONIC));
    assert_eq!(stored, plain);

    for other in [
        "legal winner thank year wave sausage worth useful legal winner thank yellow",
        "abandon",
        "",
    ] {
        request.owner_mnemonic_words = Some(words(other));
        assert!(
            validate_commit_request(&request, &active_service_config()).is_err(),
            "{other}"
        );
    }
}

#[tokio::test]
async fn activation_stores_the_hosting_and_not_the_token() {
    let root = tempfile::tempdir().unwrap();
    let paths = activation_paths(root.path());
    std::fs::create_dir_all(&paths.etc_dir).unwrap();
    let old = paths.roots.security_root.join("dns_credentials/old-domain.json");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, "{}").unwrap();

    let (prepared, signed, key) = signed_documents(Some("home.example.org"), topology()).await;
    let request = commit_request(&prepared, signed, &key, None);
    let commit = commit_of("dns_api", "acme", Some("home-example-org-1"));
    persist_activation(
        &paths,
        &FakeCertificates::default(),
        &request,
        &prepared.owner_document,
        &sn_zone_info(),
        Some(&commit),
    )
    .unwrap();

    let start_config =
        std::fs::read_to_string(paths.roots.security_root.join(START_CONFIG_FILE)).unwrap();
    assert!(!start_config.contains(TEST_TOKEN));
    let start_config: Value = serde_json::from_str(&start_config).unwrap();
    let hosting: DomainHosting =
        serde_json::from_value(start_config[START_CONFIG_DOMAIN_HOSTING].clone()).unwrap();
    assert_eq!(hosting, commit.hosting);
    hosting.validate().unwrap();
    let credential = paths
        .roots
        .security_root
        .join("dns_credentials/home-example-org-1.json");
    assert!(std::fs::read_to_string(&credential).unwrap().contains(TEST_TOKEN));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&credential).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert!(!old.exists());
    assert!(paths.etc_dir.join("node_identity.json").exists());
}

#[tokio::test]
async fn a_failed_activation_keeps_no_credential_and_no_identity() {
    let root = tempfile::tempdir().unwrap();
    let paths = activation_paths(root.path());
    // etc is a file: nothing can be written into it.
    std::fs::write(root.path().join("etc"), "x").unwrap();
    let (prepared, signed, key) = signed_documents(Some("home.example.org"), topology()).await;
    let request = commit_request(&prepared, signed, &key, None);
    let commit = commit_of("dns_api", "acme", Some("home-example-org-1"));
    assert!(persist_activation(
        &paths,
        &FakeCertificates::default(),
        &request,
        &prepared.owner_document,
        &sn_zone_info(),
        Some(&commit),
    )
    .is_err());
    assert!(!paths
        .roots
        .security_root
        .join("dns_credentials/home-example-org-1.json")
        .exists());

    let root = tempfile::tempdir().unwrap();
    let paths = activation_paths(root.path());
    let certificates = FakeCertificates::failing();
    let mut commit = commit_of("dns_api", "upload", Some("home-example-org-1"));
    commit.certificates = Some(Vec::new());
    assert!(persist_activation(
        &paths,
        &certificates,
        &request,
        &prepared.owner_document,
        &sn_zone_info(),
        Some(&commit),
    )
    .is_err());
    assert!(!paths.roots.security_root.join(START_CONFIG_FILE).exists());
    assert!(!paths.etc_dir.join("node_identity.json").exists());
    assert!(!paths
        .roots
        .security_root
        .join("dns_credentials/home-example-org-1.json")
        .exists());
}

#[tokio::test]
async fn activation_leaves_a_zone_state_the_next_boot_starts_from() {
    let root = tempfile::tempdir().unwrap();
    let paths = activation_paths(root.path());
    std::fs::create_dir_all(&paths.etc_dir).unwrap();
    let persist = |request: &CommitActiveReq| {
        persist_activation(
            &paths,
            &FakeCertificates::default(),
            request,
            &request.owner_document,
            &sn_zone_info(),
            None,
        )
        .unwrap()
    };
    let boot = || {
        let identity =
            load_local_node_identity_config(&paths.etc_dir.join("node_identity.json")).unwrap();
        crate::zone_boot_resolve::boot_without_network(&paths.etc_dir, &identity)
    };
    let (prepared, signed, key) = signed_documents(Some("home.example.org"), topology()).await;
    let first = signed.zone_document.clone();
    persist(&commit_request(&prepared, signed, &key, None));
    assert_eq!(boot().unwrap(), first);

    let (prepared, signed, key) =
        signed_documents(Some("home.example.org"), topology_of("wan_dyn", &[])).await;
    let second = signed.zone_document.clone();
    assert_ne!(first, second);
    persist(&commit_request(&prepared, signed, &key, None));
    assert_eq!(boot().unwrap(), second);
}
