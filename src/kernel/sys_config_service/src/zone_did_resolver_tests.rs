use super::*;
use serde_json::json;

#[test]
fn version_queries_use_version_id_and_version_time_only() {
    assert_eq!(parse_identifiers_query(None), Ok((None, None)));
    assert_eq!(
        parse_identifiers_query(Some("type=owner&versionId=7")),
        Ok((Some("owner".to_string()), Some(VersionQuery::Exact(7))))
    );
    assert_eq!(
        parse_identifiers_query(Some("versionTime=8&type=device")),
        Ok((Some("device".to_string()), Some(VersionQuery::Closest(8))))
    );
    // `iat` is not a query parameter of the resolver API.
    assert_eq!(
        parse_identifiers_query(Some("type=owner&iat=7")),
        Ok((Some("owner".to_string()), None))
    );
    for bad in ["versionId=7&versionTime=8", "versionId=7&versionId=8", "versionTime=soon"] {
        assert!(parse_identifiers_query(Some(bad)).is_err(), "{bad}");
    }
}

#[tokio::test]
async fn version_queries_are_answered_501_before_any_lookup() {
    let resolver = ZoneDidResolver {};
    let request = |query: &str| {
        http::Request::builder()
            .uri(format!("/1.0/identifiers/did:bns:alice?{query}"))
            .body(
                http_body_util::Full::new(bytes::Bytes::new())
                    .map_err(|never| match never {})
                    .boxed(),
            )
            .unwrap()
    };
    for query in ["type=owner&versionId=7", "type=owner&versionTime=8"] {
        let response = resolver
            .serve_request(request(query), StreamInfo::default())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_IMPLEMENTED, "{query}");
    }
    let response = resolver
        .serve_request(request("versionId=7&versionTime=8"), StreamInfo::default())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[test]
fn a_booted_zone_serves_its_device_document() {
    let root = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "zone_did_resolver::tests::booted_zone_device_document_fixture",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env("BUCKYOS_ROOT", root.path())
        .env("BUCKYOS_TEST_BOOTED_ZONE", "1")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success() && text.contains("1 passed"), "{text}");
}

// Its own process: the store is opened once, under BUCKYOS_ROOT.
#[tokio::test]
#[ignore = "subprocess fixture of a_booted_zone_serves_its_device_document"]
async fn booted_zone_device_document_fixture() {
    if std::env::var_os("BUCKYOS_TEST_BOOTED_ZONE").is_none() {
        return;
    }
    let (owner_pem, owner_public) = name_lib::generate_ed25519_key_pair();
    let owner_key = jsonwebtoken::EncodingKey::from_ed_pem(owner_pem.as_bytes()).unwrap();
    let owner_jwk: Jwk = serde_json::from_value(owner_public).unwrap();
    let (_, device_public) = name_lib::generate_ed25519_key_pair();
    let mut device =
        DeviceDocument::new_by_jwk("ood1", serde_json::from_value(device_public).unwrap());
    device.id = DID::new("web", "ood1.home.example.com");
    device.owner = DID::new("bns", "alice");
    device.zone_did = Some(DID::new("web", "home.example.com"));
    let device_jwt = device.encode(Some(&owner_key)).unwrap().to_string();
    let mut zone = ZoneDocument::new(
        DID::new("web", "home.example.com"),
        DID::new("bns", "alice"),
        owner_jwk.clone(),
    );
    zone.hostname = "home.example.com".to_string();
    zone.oods = vec!["ood1".parse().unwrap()];
    let zone_jwt = zone.encode(Some(&owner_key)).unwrap().to_string();
    {
        let store = SYS_STORE.lock().await;
        let config = serde_json::to_string(&ZoneConfig::new(zone_jwt)).unwrap();
        store.create("boot/config", &config).await.unwrap();
        store.create("devices/ood1/doc", &device_jwt).await.unwrap();
        let mut info = DeviceInfo::from_device_doc(&device);
        info.total_space = Some(1000);
        info.device_doc.extra_info.insert(
            buckyos_api::STORAGE_VOLUMES_KEY.into(),
            json!([{ "mount_point": "D:" }]),
        );
        store
            .create("devices/ood1/info", &serde_json::to_string(&info).unwrap())
            .await
            .unwrap();
    }

    let public = ZoneDidResolver {}
        .load_device_info("ood1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(public["total_space"], 1000);
    assert!(public.get(buckyos_api::STORAGE_VOLUMES_KEY).is_none());

    let response = ZoneDidResolver {}
        .serve_request(
            http::Request::builder()
                .uri("/.well-known/did.json")
                .header(http::header::HOST, "ood1.home.example.com")
                .body(
                    http_body_util::Full::new(bytes::Bytes::new())
                        .map_err(|never| match never {})
                        .boxed(),
                )
                .unwrap(),
            StreamInfo::default(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(body, device_jwt.as_bytes());
    let served = EncodedDocument::from_str(String::from_utf8(body.to_vec()).unwrap()).unwrap();
    let key = jsonwebtoken::DecodingKey::from_jwk(&owner_jwk).unwrap();
    assert_eq!(DeviceDocument::decode(&served, Some(&key)).unwrap(), device);
    let (_, other) = name_lib::generate_ed25519_key_pair();
    let other: Jwk = serde_json::from_value(other).unwrap();
    let other = jsonwebtoken::DecodingKey::from_jwk(&other).unwrap();
    assert!(DeviceDocument::decode(&served, Some(&other)).is_err());
}

#[test]
fn a_zone_publishes_the_public_profiles_of_its_users() {
    let root = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "zone_did_resolver::tests::public_profile_fixture",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env("BUCKYOS_ROOT", root.path())
        .env("BUCKYOS_TEST_PUBLIC_PROFILE", "1")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success() && text.contains("1 passed"), "{text}");
}

async fn get(path: &str, host: Option<&str>, proxied: bool) -> (StatusCode, Value) {
    let mut request = http::Request::builder().uri(path);
    if let Some(host) = host {
        request = request.header(http::header::HOST, host);
    }
    if proxied {
        request = request.header(PROXIED_HEADER, "1");
    }
    let response = ZoneDidResolver {}
        .serve_request(
            request
                .body(
                    http_body_util::Full::new(bytes::Bytes::new())
                        .map_err(|never| match never {})
                        .boxed(),
                )
                .unwrap(),
            StreamInfo::default(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test]
#[ignore = "subprocess fixture of a_zone_publishes_the_public_profiles_of_its_users"]
async fn public_profile_fixture() {
    if std::env::var_os("BUCKYOS_TEST_PUBLIC_PROFILE").is_none() {
        return;
    }
    let (owner_pem, owner_public) = name_lib::generate_ed25519_key_pair();
    let owner_key = jsonwebtoken::EncodingKey::from_ed_pem(owner_pem.as_bytes()).unwrap();
    let owner_jwk: Jwk = serde_json::from_value(owner_public).unwrap();
    let alice = DID::new("bns", "alice");
    let sam = DID::new("web", "sam.home.example.com");
    let mut zone = ZoneDocument::new(DID::new("web", "home.example.com"), alice.clone(), owner_jwk.clone());
    zone.hostname = "home.example.com".to_string();
    let zone_jwt = zone.encode(Some(&owner_key)).unwrap().to_string();
    let owner_doc = |id: &DID, name: &str| {
        serde_json::to_string(&OwnerDocument::new(id.clone(), name.to_string(), name.to_string(), owner_jwk.clone())).unwrap()
    };
    let alice_doc = owner_doc(&alice, "alice");
    let mut alice_profile = UserPrivateProfile::from(UserProfile::decode(
        &EncodedDocument::JsonLd(json!({"did": "did:bns:alice", "display_name": "Alice A.", "avatar": "data:image/png;base64,QUxJQ0U="})),
        None,
    ).unwrap());
    alice_profile.private_extra.insert("system_contact".to_string(), json!({"secret": true}));
    let mut sam_profile = UserPrivateProfile::from(UserProfile::decode(
        &EncodedDocument::JsonLd(json!({"did": sam.to_string(), "display_name": "Sam", "avatar": "data:image/png;base64,U0FN"})),
        None,
    ).unwrap());
    sam_profile.privacy.fields.insert("avatar".to_string(), ProfilePrivacyRule::private());
    {
        let store = SYS_STORE.lock().await;
        store.create("boot/config", &serde_json::to_string(&ZoneConfig::new(zone_jwt)).unwrap()).await.unwrap();
        store.create(ZONE_OWNER_USER_ID_KEY, "\"alice\"").await.unwrap();
        store.create("users/alice/doc", &alice_doc).await.unwrap();
        store.create("users/alice/profile", &serde_json::to_string(&alice_profile).unwrap()).await.unwrap();
        store.create("users/sam/doc", &owner_doc(&sam, "sam")).await.unwrap();
        store.create("users/sam/profile", &serde_json::to_string(&sam_profile).unwrap()).await.unwrap();
        store.create("users/dan/doc", &owner_doc(&DID::new("web", "dan.home.example.com"), "dan")).await.unwrap();
    }

    let (status, body) = get("/1.0/identifiers/did:bns:alice?type=user", None, false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["didDocument"]["did"], "did:bns:alice");
    assert_eq!(body["didDocument"]["display_name"], "Alice A.");
    assert_eq!(body["didDocument"]["avatar"], "data:image/png;base64,QUxJQ0U=");
    assert!(body["didDocument"].get("private_extra").is_none() && body["didDocument"].get("system_contact").is_none());
    assert_eq!(body["didDocumentMetadata"]["buckyos"]["docType"], "user");
    assert_eq!(body["didDocumentMetadata"]["buckyos"]["documentStatus"], "active");
    assert!(body["didDocumentMetadata"]["buckyos"]["docHash"].as_str().is_some_and(|h| h.starts_with("sha256:")));
    let parsed = name_client::ParsedDocument::parse(&EncodedDocument::JsonLd(body["didDocument"].clone())).unwrap();
    parsed.matches(&DID::from_str("did:bns:alice").unwrap(), &DidDocType::User).unwrap();
    assert!(parsed.revision().is_some());

    let (status, body) = get("/1.0/identifiers/did:bns:alice?type=owner", None, false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["didDocument"], serde_json::from_str::<Value>(&alice_doc).unwrap());

    let (status, body) = get("/1.0/identifiers/did:web:sam.home.example.com?type=user", None, false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["didDocument"]["did"], "did:web:sam.home.example.com");
    assert_eq!(body["didDocument"]["display_name"], "Sam");
    assert!(body["didDocument"].get("avatar").is_none());

    let (status, body) = get("/1.0/identifiers/dan?type=user", None, false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["didDocument"]["id"], "did:web:dan.home.example.com");
    assert_eq!(body["didDocument"]["name"], "dan");

    let (status, body) = get("/.well-known/user.json", Some("sam.home.example.com"), false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["did"], "did:web:sam.home.example.com");
    assert_eq!(body["display_name"], "Sam");
    assert!(body.get("didDocument").is_none());

    for proxied in [false, true] {
        let (status, _) = get("/1.0/identifiers/did:bns:nobody?type=user", None, proxied).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    }
}

const TEST_JWK: &str =
    r#"{"kty":"OKP","crv":"Ed25519","x":"qJdNEtscIYwTo-I0K7iPEt_UZdBDRd4r16jdBfNR0tM"}"#;
// 与 TEST_JWK 不同的合法形状 Ed25519 公钥（32 字节全零），模拟权威源 key rotation
const OTHER_JWK: &str =
    r#"{"kty":"OKP","crv":"Ed25519","x":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}"#;

fn test_zone_identity() -> ZoneIdentity {
    let jwk = serde_json::from_str(TEST_JWK).unwrap();
    let zone_doc = ZoneDocument::new(
        DID::new("web", "test.buckyos.io"),
        DID::new("bns", "testowner"),
        jwk,
    );
    let raw_value = serde_json::to_value(&zone_doc).unwrap();
    ZoneIdentity {
        zone_doc,
        raw: EncodedDocument::JsonLd(raw_value),
        raw_is_zone_doc: true,
    }
}

fn test_bns_zone_identity() -> ZoneIdentity {
    let jwk = serde_json::from_str(TEST_JWK).unwrap();
    let zone_doc = ZoneDocument::new(
        DID::new("bns", "devtest13"),
        DID::new("bns", "devtest13"),
        jwk,
    );
    let raw_value = serde_json::to_value(&zone_doc).unwrap();
    ZoneIdentity {
        zone_doc,
        raw: EncodedDocument::JsonLd(raw_value),
        raw_is_zone_doc: true,
    }
}

fn owner_doc_with_key(jwk_str: &str) -> OwnerDocument {
    let jwk: Jwk = serde_json::from_str(jwk_str).unwrap();
    let mut doc = OwnerDocument::new(
        DID::new("bns", "testowner"),
        "testowner".to_string(),
        "Test Owner".to_string(),
        jwk,
    );
    doc.avatar = Some("https://example.com/avatar.png".to_string());
    doc.key_scope
        .insert("#main_key".to_string(), vec!["*".to_string()]);
    doc
}

fn canonical_agent_fixture(host: &str) -> (DID, String, String) {
    let did = DID::new("web", host);
    let owner_did = DID::new("web", "alice.test.buckyos.io");
    let public_key: Jwk = serde_json::from_str(TEST_JWK).unwrap();
    let mut agent = AgentDocument::new(did.clone(), owner_did.clone(), public_key.clone());
    agent.iat = 1700000000;
    agent.exp = 2000000000;
    let agent_value = serde_json::to_value(&agent).unwrap();
    let object_id = format!("agentdoc:{}", ZoneDidResolver::sha256_hex(&agent_value.to_string()));
    let spec = json!({
        "schema_version": 1,
        "agent_id": AgentId::from_agent_did(&did).unwrap(),
        "agent_did": did,
        "agent_doc_object_id": object_id,
        "agent_doc": agent_value,
        "binding": {
            "schema_version": 1,
            "agent_did": did,
            "agent_doc_object_id": object_id,
            "target_app_instance_id": "shared-runtime.test.buckyos.io@alice",
            "service_name": "www",
            "generation": 1
        },
        "generation": 1
    });
    let mut owner = serde_json::to_value(OwnerDocument::new(owner_did, "alice".into(), "Alice".into(), public_key)).unwrap();
    owner["binded_zone_list"] = json!(["did:web:test.buckyos.io"]);
    (did, spec.to_string(), owner.to_string())
}

#[tokio::test]
async fn canonical_agent_preserves_document_and_same_zone_custody() {
    let (did, spec, owner) = canonical_agent_fixture("writer.test.buckyos.io");
    let (_, document) = ZoneDidResolver::canonical_agent_doc(&did,
        vec![("alice".into(), spec.clone(), Some(owner.clone()))]).unwrap().unwrap();
    assert_eq!(document.clone().to_json_value().unwrap(),
        serde_json::from_str::<Value>(&spec).unwrap()["agent_doc"]);
    let resolver = buckyos_api::StaticCustodyResolver::default()
        .with_doc(&did, None, document.to_json_value().unwrap())
        .with_doc(&DID::new("web", "alice.test.buckyos.io"), Some(DidDocType::Owner), serde_json::from_str(&owner).unwrap());
    assert_eq!(buckyos_api::canonical_zone_of(&resolver, &did, None).await.unwrap(),
        Some(DID::new("web", "test.buckyos.io")));
    let device = DID::new("web", "ood1.test.buckyos.io");
    let signer = buckyos_api::SignerKey {
        did: device.clone(), kid: format!("{}#main_key", device.to_string()),
        key: jsonwebtoken::DecodingKey::from_jwk(&serde_json::from_str::<Jwk>(TEST_JWK).unwrap()).unwrap(),
        doc: Some(json!({"zone_did": "did:web:test.buckyos.io"})),
    };
    assert_eq!(buckyos_api::check_custody(&resolver, &signer, &did, None).await.unwrap(), buckyos_api::Custody::SameZone);
    let other = buckyos_api::SignerKey { doc: Some(json!({"zone_did":"did:web:other.example"})), ..signer };
    assert!(buckyos_api::check_custody(&resolver, &other, &did, None).await.is_err());
}

#[test]
fn canonical_agent_rejects_inconsistent_or_ambiguous_identity() {
    let (did, raw, owner) = canonical_agent_fixture("writer.test.buckyos.io");
    let original: Value = serde_json::from_str(&raw).unwrap();
    for field in ["schema_version", "generation", "agent_id", "agent_did", "agent_doc_object_id"] {
        let mut spec = original.clone();
        spec[field] = match field {
            "schema_version" | "generation" => json!(0),
            "agent_id" => json!("impostor.test.buckyos.io"),
            "agent_did" => json!("did:web:impostor.test.buckyos.io"),
            _ => json!(format!("agentdoc:{}", "00".repeat(32))),
        };
        assert!(ZoneDidResolver::canonical_agent_doc(&did,
            vec![("alice".into(), spec.to_string(), Some(owner.clone()))]).is_err(), "{field}");
    }
    let mut wrong_runtime = original.clone();
    wrong_runtime["binding"]["target_app_instance_id"] = json!("shared-runtime.test.buckyos.io@bob");
    assert!(ZoneDidResolver::canonical_agent_doc(&did,
        vec![("alice".into(), wrong_runtime.to_string(), Some(owner.clone()))]).is_err());
    let mut wrong_owner: Value = serde_json::from_str(&owner).unwrap();
    wrong_owner["id"] = json!("did:web:bob.test.buckyos.io");
    for invalid_owner in [None, Some("broken".into()), Some(wrong_owner.to_string())] {
        assert!(ZoneDidResolver::canonical_agent_doc(&did,
            vec![("alice".into(), raw.clone(), invalid_owner)]).is_err());
    }
    assert!(ZoneDidResolver::canonical_agent_doc(&did,
        vec![("alice".into(), "broken".into(), Some(owner.clone()))]).is_err());
    assert!(ZoneDidResolver::canonical_agent_doc(&did,
        vec![("alice".into(), raw.clone(), Some(owner.clone())),
             ("bob".into(), raw.clone(), Some(owner.clone()))]).is_err());
    for other in ["writer.foreign.example", "writer.nested.test.buckyos.io", "different.test.buckyos.io"] {
        assert!(ZoneDidResolver::canonical_agent_doc(&DID::new("web", other),
            vec![("alice".into(), raw.clone(), Some(owner.clone()))]).is_err(), "{other}");
    }
    assert!(ZoneDidResolver::canonical_agent_doc(&did, vec![]).unwrap().is_none());
}

#[test]
fn canonical_agent_foreign_and_default_responses_keep_identity() {
    let (did, raw, owner) = canonical_agent_fixture("writer.foreign.example");
    let (_, doc) = ZoneDidResolver::canonical_agent_doc(&did,
        vec![("alice".into(), raw, Some(owner))]).unwrap().unwrap();
    let resolver = ZoneDidResolver {};
    assert!(matches!(resolver.classify(&test_zone_identity(), &did.to_string()), Ok(Target::Foreign(_))));
    let answer = ZoneDidResolver::active(doc, &DidDocType::Custom("agent".into()), None, true);
    let ZoneAnswer::Published(answer) = answer else { panic!("expected published") };
    let envelope = ZoneDidResolver::published_envelope(&answer);
    assert_eq!(envelope["didDocument"]["id"], did.to_string());
    assert_eq!(envelope["didDocumentMetadata"]["buckyos"]["docType"], "agent");
    assert_eq!(envelope["didDocumentMetadata"]["buckyos"]["documentStatus"], "active");
}

#[test]
fn canonical_agents_from_private_snapshot_keep_all_document_ids() {
    let Ok(path) = std::env::var("RESOLVER_AGENT_SNAPSHOT") else { return };
    let facts: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let facts = facts.as_object().unwrap();
    let mut count = 0;
    for (path, fact) in facts {
        let parts: Vec<_> = path.split('/').collect();
        if parts.len() != 5 || parts[0] != "users" || parts[2] != "agents" || parts[4] != "spec" { continue }
        let raw = fact["value"].as_str().unwrap();
        let spec: AgentSpec = serde_json::from_str(raw).unwrap();
        assert_eq!(spec.agent_id.as_str(), parts[3]);
        let owner = facts[&format!("users/{}/doc", parts[1])]["value"].as_str().unwrap();
        let (_, doc) = ZoneDidResolver::canonical_agent_doc(&spec.agent_did,
            vec![(parts[1].into(), raw.into(), Some(owner.into()))]).unwrap().unwrap();
        assert_eq!(doc.to_json_value().unwrap(), serde_json::from_str::<Value>(raw).unwrap()["agent_doc"]);
        count += 1;
    }
    assert_eq!(count, 10);
}

#[test]
fn classify_routes_zone_and_namespace_names() {
    let resolver = ZoneDidResolver {};
    let zone = test_zone_identity();

    assert!(matches!(
        resolver.classify(&zone, "did:web:test.buckyos.io"),
        Ok(Target::ZoneItself)
    ));
    let Ok(Target::InZone(short)) = resolver.classify(&zone, "did:web:ood1.test.buckyos.io")
    else {
        panic!("expected in-zone short name");
    };
    assert_eq!(short, "ood1");
    assert!(matches!(
        resolver.classify(&zone, "ood1"),
        Ok(Target::InZone(_))
    ));
    assert!(matches!(
        resolver.classify(&zone, "did:web:other.example.com"),
        Ok(Target::Foreign(_))
    ));
    assert!(matches!(
        resolver.classify(&zone, "did:bns:alice"),
        Ok(Target::Foreign(_))
    ));

    let bns_zone = test_bns_zone_identity();
    assert!(matches!(
        resolver.classify(&bns_zone, "did:bns:devtest13"),
        Ok(Target::ZoneItself)
    ));
    let Ok(Target::InZone(short)) = resolver.classify(&bns_zone, "did:bns:ood1.devtest13")
    else {
        panic!("expected BNS device to be an in-zone child");
    };
    assert_eq!(short, "ood1");
}

#[test]
fn classify_rejects_key_class_dids() {
    let resolver = ZoneDidResolver {};
    let zone = test_zone_identity();
    assert!(resolver.classify(&zone, "did:dev:abcdefg").is_err());
    assert!(resolver.classify(&zone, "did:key:z6Mk").is_err());
}

#[test]
fn parse_doc_type_maps_default_aliases() {
    assert!(matches!(parse_doc_type(None), DidDocType::Zone));
    assert!(matches!(
        parse_doc_type(Some("did".to_string())),
        DidDocType::Zone
    ));
    assert!(matches!(
        parse_doc_type(Some("".to_string())),
        DidDocType::Zone
    ));
    assert!(matches!(
        parse_doc_type(Some("device".to_string())),
        DidDocType::Device
    ));
    match parse_doc_type(Some("agent".to_string())) {
        DidDocType::Custom(t) => assert_eq!(t, "agent"),
        other => panic!("unexpected doc type {:?}", other.as_str()),
    }
}

#[test]
fn escape_cache_segment_is_unambiguous_and_readable() {
    // 常规 DID 原样保持人类可读
    assert_eq!(
        ZoneDidResolver::escape_cache_segment("did:bns:alice"),
        "did:bns:alice"
    );
    // did:web 端口写法里的 '%' 必须转义，避免与转义序列混淆
    assert_eq!(
        ZoneDidResolver::escape_cache_segment("did:web:example.com%3A3000"),
        "did:web:example.com%253A3000"
    );
    // '/' 不能穿透 store 键层级
    assert_eq!(ZoneDidResolver::escape_cache_segment("a/b"), "a%2Fb");
    let base = ZoneDidResolver::cache_key_base(&DID::new("bns", "alice"), &DidDocType::Owner);
    assert_eq!(base, "resolver/cache/did:bns:alice/owner");
}

#[test]
fn published_envelope_carries_status_and_anchor() {
    let jwt = "header.payload.sig".to_string();
    let expected_hash = format!("sha256:{}", ZoneDidResolver::sha256_hex(jwt.as_str()));
    let answer = PublishedAnswer {
        status: PublishedStatus::Active,
        document: Some(EncodedDocument::Jwt(jwt.clone())),
        doc_type: DidDocType::Device,
        version: Some(7),
        effective_owner: Some(DID::new("bns", "testowner")),
        authority_seq: Some(9),
        doc_hash: None,
        with_hash: true,
        migration_target: None,
    };
    let envelope = ZoneDidResolver::published_envelope(&answer);
    assert_eq!(
        envelope["didResolutionMetadata"]["contentType"],
        "application/did+jwt"
    );
    assert_eq!(envelope["didDocument"], Value::String(jwt));
    let buckyos = &envelope["didDocumentMetadata"]["buckyos"];
    assert_eq!(buckyos["documentStatus"], "active");
    assert_eq!(buckyos["docType"], "device");
    assert_eq!(buckyos["documentVersion"], 7);
    assert_eq!(buckyos["effectiveOwner"], "did:bns:testowner");
    assert_eq!(buckyos["authoritySeq"], 9);
    assert_eq!(buckyos["docHash"], expected_hash);
    assert_eq!(envelope["didDocumentMetadata"]["versionId"], "7");
    assert_eq!(envelope["didDocumentMetadata"]["deactivated"], false);
}

#[test]
fn published_envelope_pins_cache_doc_hash_over_computed() {
    let answer = PublishedAnswer {
        status: PublishedStatus::Active,
        document: Some(EncodedDocument::JsonLd(json!({"marker": "doc"}))),
        doc_type: DidDocType::Owner,
        version: None,
        effective_owner: None,
        authority_seq: None,
        doc_hash: Some("sha256:pinned".to_string()),
        with_hash: true,
        migration_target: None,
    };
    let envelope = ZoneDidResolver::published_envelope(&answer);
    assert_eq!(
        envelope["didDocumentMetadata"]["buckyos"]["docHash"],
        "sha256:pinned"
    );
}

#[test]
fn missing_envelope_is_answer_not_transport_error() {
    let envelope = ZoneDidResolver::missing_envelope(&DidDocType::Owner);
    assert_eq!(envelope["didResolutionMetadata"]["error"], "notFound");
    assert_eq!(envelope["didDocument"], Value::Null);
    assert_eq!(
        envelope["didDocumentMetadata"]["buckyos"]["documentStatus"],
        "missing"
    );
}

#[test]
fn answer_status_codes_follow_contract() {
    // JWT 文档：进 DID Resolution Result 信封（didDocument 为 JWT 字符串）。
    let active_jwt = ZoneDidResolver::active(
        EncodedDocument::Jwt("a.b.c".to_string()),
        &DidDocType::Device,
        None,
        false,
    );
    let (status, content_type, body) = ZoneDidResolver::answer_to_response("x", active_jwt);
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type, CONTENT_TYPE_RESOLUTION);
    let envelope: Value = serde_json::from_str(body.as_str()).unwrap();
    assert_eq!(envelope["didDocument"], "a.b.c");
    assert_eq!(
        envelope["didResolutionMetadata"]["contentType"],
        "application/did+jwt"
    );
    assert_eq!(
        envelope["didDocumentMetadata"]["buckyos"]["documentStatus"],
        "active"
    );

    // JSON 文档：完整 DID Resolution Result 信封
    let active_json = ZoneDidResolver::active(
        EncodedDocument::JsonLd(json!({"marker": "doc"})),
        &DidDocType::Info,
        None,
        false,
    );
    let (status, content_type, body) = ZoneDidResolver::answer_to_response("x", active_json);
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type, CONTENT_TYPE_RESOLUTION);
    let envelope: Value = serde_json::from_str(body.as_str()).unwrap();
    assert_eq!(envelope["didDocument"]["marker"], "doc");
    assert_eq!(
        envelope["didDocumentMetadata"]["buckyos"]["documentStatus"],
        "active"
    );
    // Info 类没有"已发布 body"语义，不带 docHash
    assert!(envelope["didDocumentMetadata"]["buckyos"]
        .get("docHash")
        .is_none());

    let (status, _, _) =
        ZoneDidResolver::answer_to_response("x", ZoneAnswer::Missing(DidDocType::Device));
    assert_eq!(status, StatusCode::NOT_FOUND);

    // zone 外名字必须是 503：客户端只对 502/503/504 回退本机解析
    let (status, _, _) =
        ZoneDidResolver::answer_to_response("x", ZoneAnswer::NoOpinion("not ours".to_string()));
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);

    let (status, _, _) =
        ZoneDidResolver::answer_to_response("x", ZoneAnswer::BadRequest("bad".to_string()));
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 版本查询：501 + historicalQuerySupported=false（协议 §7.4）
    let (status, _, body) = ZoneDidResolver::answer_to_response(
        "x",
        ZoneAnswer::HistoricalNotSupported("no history".to_string()),
    );
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
    let value: Value = serde_json::from_str(body.as_str()).unwrap();
    assert_eq!(
        value["didDocumentMetadata"]["buckyos"]["historicalQuerySupported"],
        false
    );

    let (status, _, _) =
        ZoneDidResolver::answer_to_response("x", ZoneAnswer::Internal("boom".to_string()));
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);

    let (status, _, body) =
        ZoneDidResolver::answer_to_response("self", ZoneAnswer::Bare(json!({"hostname": "h"})));
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("hostname"));
}

// ---------------- resolver/cache ----------------

#[test]
fn cache_active_entry_requires_inline_doc() {
    let state = json!({"document_status": "active"}).to_string();
    assert!(ZoneDidResolver::cache_answer(state.as_str(), None, &DidDocType::Owner).is_err());

    let doc = json!({"marker": "cached", "iat": 3}).to_string();
    let answer =
        ZoneDidResolver::cache_answer(state.as_str(), Some(doc), &DidDocType::Owner).unwrap();
    let ZoneAnswer::Published(published) = answer else {
        panic!("expected published answer");
    };
    assert_eq!(published.status, PublishedStatus::Active);
    // state 未给 document_version 时回落到文档 revision iat
    assert_eq!(published.version, Some(3));
}

#[test]
fn document_version_falls_back_to_exp_derived_iat() {
    let document = EncodedDocument::JsonLd(json!({
        "exp": DEFAULT_EXPIRE_TIME + 7,
    }));
    assert_eq!(ZoneDidResolver::doc_version(&document), Some(7));
}

#[test]
fn cache_state_fields_flow_into_envelope() {
    let state = json!({
        "document_status": "active",
        "document_version": 5,
        "effective_owner": "did:bns:alice",
        "authority_seq": 2,
        "doc_hash": "sha256:pinned",
        "updated_at": 0,
        "updated_by": "admin",
    })
    .to_string();
    let doc = json!({"marker": "cached", "iat": 5}).to_string();
    let answer =
        ZoneDidResolver::cache_answer(state.as_str(), Some(doc), &DidDocType::Owner).unwrap();
    let (status, content_type, body) = ZoneDidResolver::answer_to_response("x", answer);
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type, CONTENT_TYPE_RESOLUTION);
    let envelope: Value = serde_json::from_str(body.as_str()).unwrap();
    let buckyos = &envelope["didDocumentMetadata"]["buckyos"];
    assert_eq!(buckyos["documentVersion"], 5);
    assert_eq!(buckyos["effectiveOwner"], "did:bns:alice");
    assert_eq!(buckyos["authoritySeq"], 2);
    assert_eq!(buckyos["docHash"], "sha256:pinned");
}

#[test]
fn cache_rejects_document_version_that_differs_from_iat() {
    let state = json!({
        "document_status": "active",
        "document_version": 6,
    })
    .to_string();
    let doc = json!({"marker": "cached", "iat": 5}).to_string();
    let error = ZoneDidResolver::cache_answer(state.as_str(), Some(doc), &DidDocType::Owner)
        .err()
        .unwrap();
    assert!(error.contains("does not match document iat"));
}

#[test]
fn cache_missing_is_strong_negative_answer() {
    let state = json!({"document_status": "missing"}).to_string();
    let answer =
        ZoneDidResolver::cache_answer(state.as_str(), None, &DidDocType::Zone).unwrap();
    let (status, _, body) = ZoneDidResolver::answer_to_response("x", answer);
    assert_eq!(status, StatusCode::NOT_FOUND);
    let envelope: Value = serde_json::from_str(body.as_str()).unwrap();
    assert_eq!(
        envelope["didDocumentMetadata"]["buckyos"]["documentStatus"],
        "missing"
    );
}

#[test]
fn cache_revocation_maps_to_410_with_deactivated() {
    for negative in ["revoked", "tombstoned"] {
        let state = json!({"document_status": negative}).to_string();
        let answer =
            ZoneDidResolver::cache_answer(state.as_str(), None, &DidDocType::Zone).unwrap();
        let (status, _, body) = ZoneDidResolver::answer_to_response("x", answer);
        assert_eq!(status, StatusCode::GONE);
        let envelope: Value = serde_json::from_str(body.as_str()).unwrap();
        assert_eq!(envelope["didDocumentMetadata"]["deactivated"], true);
        assert_eq!(
            envelope["didDocumentMetadata"]["buckyos"]["documentStatus"],
            negative
        );
    }
}

#[test]
fn cache_migrated_requires_target_and_expired_allows_missing_doc() {
    let state = json!({"document_status": "migrated"}).to_string();
    assert!(ZoneDidResolver::cache_answer(state.as_str(), None, &DidDocType::Zone).is_err());

    let state = json!({
        "document_status": "migrated",
        "migration_target": "did:bns:new-home",
    })
    .to_string();
    let answer =
        ZoneDidResolver::cache_answer(state.as_str(), None, &DidDocType::Zone).unwrap();
    let (status, _, body) = ZoneDidResolver::answer_to_response("x", answer);
    assert_eq!(status, StatusCode::OK);
    let envelope: Value = serde_json::from_str(body.as_str()).unwrap();
    assert_eq!(
        envelope["didDocumentMetadata"]["buckyos"]["migrationTarget"],
        "did:bns:new-home"
    );

    let state = json!({"document_status": "expired"}).to_string();
    let answer =
        ZoneDidResolver::cache_answer(state.as_str(), None, &DidDocType::Zone).unwrap();
    let (status, _, body) = ZoneDidResolver::answer_to_response("x", answer);
    assert_eq!(status, StatusCode::OK);
    let envelope: Value = serde_json::from_str(body.as_str()).unwrap();
    assert_eq!(
        envelope["didDocumentMetadata"]["buckyos"]["documentStatus"],
        "expired"
    );
    assert_eq!(envelope["didDocument"], Value::Null);
}

#[test]
fn cache_answer_rejects_corrupt_state() {
    assert!(ZoneDidResolver::cache_answer("not json", None, &DidDocType::Zone).is_err());
    let state = json!({"document_status": "banana"}).to_string();
    assert!(ZoneDidResolver::cache_answer(state.as_str(), None, &DidDocType::Zone).is_err());
    let state = json!({"other": 1}).to_string();
    assert!(ZoneDidResolver::cache_answer(state.as_str(), None, &DidDocType::Zone).is_err());
}

#[test]
fn did_json_slot_is_the_default_entry() {
    assert_eq!(
        ZoneDidResolver::cache_key_base(&DID::new("bns", "g1.alice"), &DEFAULT_DID_DOC_TYPE),
        "resolver/cache/did:bns:g1.alice/did"
    );
}

#[test]
fn did_json_answers_default_and_its_declared_type() {
    let group = DidDocType::custom("group");
    let state = json!({"document_status": "active", "doc_type": "group"}).to_string();
    let doc = json!({"id": "did:bns:g1.alice", "entity_type": "group", "iat": 7}).to_string();
    for requested in [DEFAULT_DID_DOC_TYPE, group.clone()] {
        let DefaultSlot::Answer(ZoneAnswer::Published(published)) =
            ZoneDidResolver::default_slot_answer(&state, Some(doc.clone()), &requested).unwrap()
        else {
            panic!("did.json should answer {}", requested);
        };
        assert_eq!(published.doc_type, group);
        let envelope = ZoneDidResolver::published_envelope(&published);
        assert_eq!(envelope["didDocumentMetadata"]["buckyos"]["docType"], "group");
    }
    assert!(matches!(
        ZoneDidResolver::default_slot_answer(&state, Some(doc), &DidDocType::Owner).unwrap(),
        DefaultSlot::Pass
    ));
}

#[test]
fn did_json_of_a_multi_type_did_follows_the_default_type() {
    let state = json!({"document_status": "active", "doc_type": "group"}).to_string();
    assert!(matches!(
        ZoneDidResolver::default_slot_answer(&state, None, &DEFAULT_DID_DOC_TYPE).unwrap(),
        DefaultSlot::Follow(t) if t == DidDocType::custom("group")
    ));
    assert!(matches!(
        ZoneDidResolver::default_slot_answer(&state, None, &DidDocType::custom("group")).unwrap(),
        DefaultSlot::Pass
    ));
    let untyped = json!({"document_status": "active"}).to_string();
    assert!(ZoneDidResolver::default_slot_answer(&untyped, None, &DEFAULT_DID_DOC_TYPE).is_err());
}

#[test]
fn did_json_tombstone_covers_its_declared_type() {
    let state = json!({"document_status": "tombstoned", "doc_type": "group"}).to_string();
    for requested in [DEFAULT_DID_DOC_TYPE, DidDocType::custom("group")] {
        let DefaultSlot::Answer(ZoneAnswer::Published(published)) =
            ZoneDidResolver::default_slot_answer(&state, None, &requested).unwrap()
        else {
            panic!("tombstone should answer {}", requested);
        };
        assert_eq!(published.status, PublishedStatus::Tombstoned);
    }
}

#[test]
fn did_json_owner_doc_is_guarded_by_its_actual_type() {
    let zone = test_zone_identity();
    let rotated = owner_doc_with_key(OTHER_JWK);
    let state = json!({"document_status": "active", "doc_type": "owner"}).to_string();
    let doc = serde_json::to_string(&serde_json::to_value(&rotated).unwrap()).unwrap();
    let DefaultSlot::Answer(answer) =
        ZoneDidResolver::default_slot_answer(&state, Some(doc), &DEFAULT_DID_DOC_TYPE).unwrap()
    else {
        panic!("did.json should answer");
    };
    let ZoneAnswer::Published(published) = ZoneDidResolver::guard_cache_hit(&zone, answer)
    else {
        panic!("expected published answer");
    };
    let Some(EncodedDocument::JsonLd(merged)) = &published.document else {
        panic!("expected merged json document");
    };
    let expected_jwk: Value = serde_json::from_str(TEST_JWK).unwrap();
    assert_eq!(merged["verificationMethod"][0]["publicKeyJwk"], expected_jwk);
}

// ---------------- zone owner 的 Root Trust 锚定 ----------------

#[test]
fn owner_doc_with_matching_key_is_served_verbatim() {
    let zone = test_zone_identity();
    let owner_doc = owner_doc_with_key(TEST_JWK);
    let encoded = EncodedDocument::Jwt("stored.owner.jwt".to_string());
    let answer =
        ZoneDidResolver::guarded_owner_active(&zone, owner_doc, encoded, &DidDocType::Owner);
    let ZoneAnswer::Published(published) = answer else {
        panic!("expected published answer");
    };
    // key material 一致：原样返回（签名保留）
    assert_eq!(
        published.document,
        Some(EncodedDocument::Jwt("stored.owner.jwt".to_string()))
    );
    assert_eq!(
        published.effective_owner,
        Some(DID::new("bns", "testowner"))
    );
}

#[test]
fn owner_doc_with_rotated_key_is_merged_onto_local_root_trust() {
    let zone = test_zone_identity();
    let owner_doc = owner_doc_with_key(OTHER_JWK);
    let encoded_value = serde_json::to_value(&owner_doc).unwrap();
    let answer = ZoneDidResolver::guarded_owner_active(
        &zone,
        owner_doc,
        EncodedDocument::JsonLd(encoded_value),
        &DidDocType::Owner,
    );
    let ZoneAnswer::Published(published) = answer else {
        panic!("expected published answer");
    };
    let Some(EncodedDocument::JsonLd(merged)) = published.document else {
        panic!("expected merged json document");
    };
    // key material 锚定本地 Root Trust（zone doc 的默认 key）
    let expected_jwk: Value = serde_json::from_str(TEST_JWK).unwrap();
    assert_eq!(
        merged["verificationMethod"][0]["publicKeyJwk"],
        expected_jwk
    );
    assert_eq!(merged["authentication"], json!(["#main_key"]));
    // 非密钥 profile 字段来自权威源
    assert_eq!(merged["id"], "did:bns:testowner");
    assert_eq!(merged["avatar"], "https://example.com/avatar.png");
    // keyScope 回落到本地基线（清空）：扩 key scope 必须走维护流程
    assert!(merged.get("keyScope").is_none());
    assert!(merged.get("buckyos:scopes").is_none());
}

#[test]
fn self_owned_zone_answers_owner_queries_for_itself() {
    let self_owned = test_bns_zone_identity();
    assert!(self_owned.self_owned_owner_query(&DidDocType::Owner));
    assert!(self_owned.self_owned_owner_query(&DidDocType::User));
    assert!(!self_owned.self_owned_owner_query(&DidDocType::Device));
    assert!(!test_zone_identity().self_owned_owner_query(&DidDocType::Owner));
}

#[test]
fn minimal_zone_owner_doc_projects_local_root_trust() {
    let zone = test_zone_identity();
    let minimal = ZoneDidResolver::minimal_zone_owner_doc(&zone).unwrap();
    assert_eq!(minimal["id"], "did:bns:testowner");
    let expected_jwk: Value = serde_json::from_str(TEST_JWK).unwrap();
    assert_eq!(
        minimal["verificationMethod"][0]["publicKeyJwk"],
        expected_jwk
    );
    let binded = minimal["binded_zone_list"].as_array().unwrap();
    assert_eq!(binded[0], "did:web:test.buckyos.io");
}

#[test]
fn cache_hit_for_zone_owner_doc_is_also_guarded() {
    let zone = test_zone_identity();
    let rotated = owner_doc_with_key(OTHER_JWK);
    let doc_str = serde_json::to_string(&serde_json::to_value(&rotated).unwrap()).unwrap();
    let state = json!({
        "document_status": "active",
        "doc_hash": "sha256:pinned-by-admin",
    })
    .to_string();
    let answer =
        ZoneDidResolver::cache_answer(state.as_str(), Some(doc_str), &DidDocType::Owner)
            .unwrap();
    let guarded = ZoneDidResolver::guard_cache_hit(&zone, answer);
    let ZoneAnswer::Published(published) = guarded else {
        panic!("expected published answer");
    };
    let Some(EncodedDocument::JsonLd(merged)) = &published.document else {
        panic!("expected merged json document");
    };
    let expected_jwk: Value = serde_json::from_str(TEST_JWK).unwrap();
    assert_eq!(
        merged["verificationMethod"][0]["publicKeyJwk"],
        expected_jwk
    );
    // body 被替换后，管理员钉的 doc_hash 不再成立，必须改为对返回 body 现算
    assert!(published.doc_hash.is_none());
    assert!(published.with_hash);

    // 非 zone owner 的 cache 命中不受影响
    let other_state = json!({"document_status": "active"}).to_string();
    let other_doc = serde_json::to_string(
        &serde_json::to_value(&OwnerDocument::new(
            DID::new("bns", "alice"),
            "alice".to_string(),
            "Alice".to_string(),
            serde_json::from_str(OTHER_JWK).unwrap(),
        ))
        .unwrap(),
    )
    .unwrap();
    let answer = ZoneDidResolver::cache_answer(
        other_state.as_str(),
        Some(other_doc),
        &DidDocType::Owner,
    )
    .unwrap();
    let untouched = ZoneDidResolver::guard_cache_hit(&zone, answer);
    let ZoneAnswer::Published(published) = untouched else {
        panic!("expected published answer");
    };
    let Some(EncodedDocument::JsonLd(doc)) = &published.document else {
        panic!("expected json document");
    };
    let other_jwk: Value = serde_json::from_str(OTHER_JWK).unwrap();
    assert_eq!(doc["verificationMethod"][0]["publicKeyJwk"], other_jwk);
}

// ---------------- 静态发布面 ----------------

#[test]
fn parse_well_known_file_maps_suffixes() {
    assert_eq!(
        parse_well_known_file("did.json").unwrap(),
        ("did".to_string(), false)
    );
    assert_eq!(
        parse_well_known_file("boot.jwt").unwrap(),
        ("boot".to_string(), true)
    );
    assert_eq!(
        parse_well_known_file("device").unwrap(),
        ("device".to_string(), false)
    );
    assert!(parse_well_known_file("foo.bar.json").is_err());
    assert!(parse_well_known_file("foo.png").is_err());
    assert!(parse_well_known_file(".json").is_err());
    assert!(parse_well_known_file("a/b").is_err());
}

#[test]
fn static_surface_serves_bare_documents_without_envelope() {
    // JSON 文档 → 裸 JSON body
    let active_json = ZoneDidResolver::active(
        EncodedDocument::JsonLd(json!({"marker": "zone-doc"})),
        &DidDocType::Zone,
        None,
        true,
    );
    let (status, content_type, body) =
        ZoneDidResolver::answer_to_static_response("x", active_json, false);
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type, CONTENT_TYPE_DID_JSON);
    let value: Value = serde_json::from_str(body.as_str()).unwrap();
    assert_eq!(value["marker"], "zone-doc");
    assert!(value.get("didDocumentMetadata").is_none());

    // JWT 文档 → JWT 原文
    let active_jwt = ZoneDidResolver::active(
        EncodedDocument::Jwt("a.b.c".to_string()),
        &DidDocType::Boot,
        None,
        true,
    );
    let (status, content_type, body) =
        ZoneDidResolver::answer_to_static_response("x", active_jwt, false);
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type, CONTENT_TYPE_DID_JWT);
    assert_eq!(body, "a.b.c");

    // .jwt 强类型入口对 JSON 文档 404
    let active_json = ZoneDidResolver::active(
        EncodedDocument::JsonLd(json!({"marker": "zone-doc"})),
        &DidDocType::Zone,
        None,
        true,
    );
    let (status, _, _) = ZoneDidResolver::answer_to_static_response("x", active_json, true);
    assert_eq!(status, StatusCode::NOT_FOUND);

    // miss 是裸 404，不带 resolution 信封（静态面没有状态语义）
    let (status, _, body) = ZoneDidResolver::answer_to_static_response(
        "x",
        ZoneAnswer::Missing(DidDocType::Device),
        false,
    );
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!body.contains("didDocumentMetadata"));

    // 吊销登记在静态面映射为裸 410
    let state = json!({"document_status": "revoked"}).to_string();
    let answer =
        ZoneDidResolver::cache_answer(state.as_str(), None, &DidDocType::Zone).unwrap();
    let (status, _, _) = ZoneDidResolver::answer_to_static_response("x", answer, false);
    assert_eq!(status, StatusCode::GONE);
}
