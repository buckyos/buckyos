mod common;

use common::*;
use config_feed::*;
use serde_json::json;

#[test]
fn trust_document_validation() {
    let key = TestKey::new("did:web:a.example");
    let ok = json!({"publishers": [key.entry(100)]}).to_string();
    let doc = parse_trust_document(&ok).unwrap();
    assert_eq!(doc.publishers[0].trust_for("aicc"), 100);

    let too_high = json!({"publishers": [key.entry(900)]}).to_string();
    assert!(parse_trust_document(&too_high)
        .unwrap_err()
        .to_string()
        .contains("899"));

    let not_did = json!({"publishers": [{"did": "buckyos.org", "trust": {"*": 1}}]}).to_string();
    assert!(parse_trust_document(&not_did).is_err());

    let other = TestKey::new("did:web:b.example");
    let mut dup = other.entry(10);
    dup.keys[0].kid = key.kid.clone();
    let dup_kid = json!({"publishers": [key.entry(100), dup]}).to_string();
    assert!(parse_trust_document(&dup_kid)
        .unwrap_err()
        .to_string()
        .contains("more than once"));

    let dup_did = json!({"publishers": [key.entry(100), key.entry(5)]}).to_string();
    assert!(parse_trust_document(&dup_did).is_err());

    let rsa = json!({"publishers": [{"did": "did:web:c.example",
        "keys": [{"kid": "k", "jwk": {"kty": "RSA", "n": "AQAB", "e": "AQAB"}}]}]})
    .to_string();
    assert!(parse_trust_document(&rsa).is_err());

    let unknown_field = json!({"publishers": [], "extra": 1}).to_string();
    assert!(parse_trust_document(&unknown_field).is_err());

    let blocked =
        json!({"publishers": [{"did": "did:bns:buckyos", "trust": {"*": -1}}]}).to_string();
    let doc = parse_trust_document(&blocked).unwrap();
    assert_eq!(doc.publishers[0].trust_for("aicc"), -1);
}

#[test]
fn sources_document_validation() {
    let doc = parse_sources_document(
        r#"{"sources":[{"url":"https://buckyos.org/config_feed/"},{"url":"http://10.0.0.2:8080/cf","enabled":false,"interval_secs":600,"channel":"beta"}]}"#,
    )
    .unwrap();
    assert_eq!(doc.sources[0].url, "https://buckyos.org/config_feed");
    assert_eq!(doc.sources[0].interval_secs, DEFAULT_INTERVAL_SECS);
    assert_eq!(doc.sources[0].channel, "stable");
    assert!(doc.sources[0].enabled);
    assert!(!doc.sources[1].enabled);

    for bad in [
        r#"{"sources":[{"url":"ftp://x.example/cf"}]}"#,
        r#"{"sources":[{"url":"https://user:pw@x.example/cf"}]}"#,
        r#"{"sources":[{"url":"https://x.example/cf?token=1"}]}"#,
        r#"{"sources":[{"url":"https://x.example/cf","interval_secs":5}]}"#,
        r#"{"sources":[{"url":"https://x.example/cf","channel":"../x"}]}"#,
        r#"{"sources":[{"url":"https://x.example/cf"},{"url":"https://x.example/cf/"}]}"#,
    ] {
        assert!(parse_sources_document(bad).is_err(), "{bad}");
    }
}

#[test]
fn effective_settings_layers_and_origins() {
    let key = TestKey::new("did:web:buckyos.org");
    let system = TrustDocument {
        publishers: vec![key.entry(300)],
    };
    let sources = SourcesDocument {
        sources: vec![SourceConfig::new("https://a.example/cf")],
    };
    let mut local_source = SourceConfig::new("https://a.example/cf");
    local_source.enabled = false;
    let local = LocalTestDocument {
        publishers: vec![],
        sources: vec![local_source],
    };
    let eff = EffectiveSettings::compose(
        default_publishers(),
        vec![SourceConfig::new("https://default.example/cf")],
        Some(&system),
        Some(&sources),
        Some(&local),
    );
    let official = eff
        .publishers
        .iter()
        .find(|p| p.entry.did == "did:web:buckyos.org")
        .unwrap();
    assert_eq!(official.origin, SettingOrigin::System);
    assert_eq!(official.entry.trust_for("aicc"), 300);
    let bns = eff
        .publishers
        .iter()
        .find(|p| p.entry.did == "did:bns:buckyos")
        .unwrap();
    assert_eq!(
        (bns.origin, bns.entry.trust_for("x")),
        (SettingOrigin::Default, 100)
    );
    assert_eq!(eff.sources.len(), 2);
    assert_eq!(eff.sources[1].origin, SettingOrigin::LocalTest);
    assert!(!eff.sources[1].config.enabled);
    let table = eff.trust_table();
    assert_eq!(table.trust("did:web:unknown", "aicc"), -1);
    assert!(table.key(&key.kid).is_some());
}

#[test]
fn defaults() {
    let publishers = default_publishers();
    assert_eq!(
        publishers
            .iter()
            .map(|p| p.did.as_str())
            .collect::<Vec<_>>(),
        OFFICIAL_PUBLISHERS.to_vec()
    );
    let table = TrustTable::new(publishers.clone());
    for publisher in publishers {
        assert_eq!(publisher.trust_for("aicc"), OFFICIAL_PUBLISHER_TRUST);
        assert!(!publisher.keys.is_empty());
        for key in publisher.keys {
            assert_eq!(table.key(&key.kid).unwrap().0, publisher.did);
        }
    }
    assert_eq!(
        default_sources(),
        vec![SourceConfig::new("https://aimeta.buckyos.org")]
    );
    assert_eq!(DEFAULT_INTERVAL_SECS, 6 * 3600);
}

#[test]
fn ambiguous_kid_resolves_to_nothing() {
    let a = TestKey::new("did:web:a.example");
    let b = TestKey::new("did:web:b.example");
    let mut b_entry = b.entry(10);
    b_entry.keys[0].kid = a.kid.clone();
    let table = TrustTable::new(vec![a.entry(100), b_entry]);
    assert!(table.key(&a.kid).is_none());
    assert_eq!(table.warnings().len(), 1);
}

#[test]
fn did_file_name_is_injective_and_safe() {
    assert_eq!(
        did_file_name("did:web:buckyos.org"),
        "did_3Aweb_3Abuckyos.org"
    );
    assert_ne!(did_file_name("did:web:a_b"), did_file_name("did:web:a:b"));
    assert!(did_file_name("did:web:x/../y")
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)));
}

#[test]
fn item_round_trip_and_content_id() {
    let a = build_item(
        "aicc",
        "model_driver",
        "openai",
        10,
        1,
        json!({"b": 1, "a": [1, 2]}),
    )
    .unwrap();
    let parsed = parse_item(a.canonical_json().unwrap().as_bytes()).unwrap();
    assert_eq!(parsed, a);
    assert_eq!(a.obj_id.obj_type, OBJ_TYPE_ITEM);
    let pretty = serde_json::to_vec_pretty(&a.to_json()).unwrap();
    assert_eq!(
        parse_item(&pretty).unwrap().obj_id,
        a.obj_id,
        "ObjId is over JCS"
    );

    let later = build_item(
        "aicc",
        "model_driver",
        "openai",
        20,
        1,
        json!({"a": [1, 2], "b": 1}),
    )
    .unwrap();
    assert_ne!(later.obj_id, a.obj_id);
    assert_eq!(
        content_obj_id(&later.content).unwrap(),
        content_obj_id(&a.content).unwrap()
    );
    assert_eq!(
        content_obj_id(&a.content).unwrap().obj_type,
        OBJ_TYPE_CONTENT
    );

    assert!(parse_item(br#"{"namespace":"aicc","kind":"k","id":"i","iat":1,"schema_version":1,"content":{},"x":1}"#).is_err());
    assert!(build_item("AICC", "k", "i", 1, 1, json!({})).is_err());
}
