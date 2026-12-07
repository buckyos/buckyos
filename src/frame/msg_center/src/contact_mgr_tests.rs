use super::*;
use serde_json::json;
use tempfile::tempdir;

fn binding(platform: &str, account_id: &str) -> AccountBinding {
    AccountBinding {
        platform: platform.to_string(),
        account_id: account_id.to_string(),
        display_id: account_id.to_string(),
        tunnel_instance_id: format!("{}-default", platform),
        account_type: String::new(),
        endpoint_did: None,
        last_active_at: 1,
        meta: HashMap::new(),
    }
}

async fn new_test_mgr() -> (ContactMgr, tempfile::TempDir) {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("contacts.sqlite3");
    let db_path = db_path.to_string_lossy().replace('\\', "/");
    let conn = format!("sqlite:///{}?mode=rwc", db_path);
    let msg_box_db = MsgBoxDbMgr::open_default_sqlite(&conn).await.unwrap();
    let mgr = ContactMgr::new_with_msg_box(msg_box_db).await.unwrap();
    (mgr, temp_dir)
}

async fn stored_contact_payloads(mgr: &ContactMgr, owner: &DID) -> Vec<String> {
    sqlx::query("SELECT payload FROM contacts WHERE owner_key = ? ORDER BY did")
        .bind(owner.to_string())
        .fetch_all(mgr.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| row.try_get::<String, _>("payload").unwrap())
        .collect()
}

#[tokio::test(flavor = "current_thread")]
async fn stored_contacts_in_old_format_are_rejected_and_kept() {
    let owner = DID::new("bns", "alice");
    for payload in [
        json!({"did":"did:bns:bob","name":"Bob","source":"shared","is_verified":true,
            "access_level":"allow","groups":["zone_user","users"],"tags":["zone_user"],"created_at":1,"updated_at":1}),
        json!({"did":"did:bns:bob","name":"Bob","source":"manual_create","is_verified":true,
            "access_level":"friend","created_at":1,"updated_at":1}),
    ] {
        let (mgr, _tmp) = new_test_mgr().await;
        sqlx::query("INSERT INTO contacts (owner_key, did, payload) VALUES (?, ?, ?)")
            .bind(owner.to_string())
            .bind("did:bns:bob")
            .bind(payload.to_string())
            .execute(mgr.pool())
            .await
            .unwrap();

        let error = mgr
            .get_contact(DID::new("bns", "bob"), Some(owner.clone()))
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(buckyos_api::completed_install::PRE_RELEASE_DATA_HINT),
            "{error}"
        );
        assert!(mgr
            .check_access_permission(DID::new("bns", "bob"), None, Some(owner.clone()))
            .await
            .is_err());
        assert_eq!(
            stored_contact_payloads(&mgr, &owner).await,
            vec![payload.to_string()]
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn stored_current_contact_with_defaults_loads() {
    let (mgr, _tmp) = new_test_mgr().await;
    let owner = DID::new("bns", "alice");
    sqlx::query("INSERT INTO contacts (owner_key, did, payload) VALUES (?, ?, ?)")
        .bind(owner.to_string())
        .bind("did:bns:eve")
        .bind(
            json!({"did":"did:bns:eve","name":"Eve","source":"manual_create","is_verified":true,
                "access_level":"allow","created_at":1,"updated_at":1})
            .to_string(),
        )
        .execute(mgr.pool())
        .await
        .unwrap();
    let eve = mgr
        .get_contact(DID::new("bns", "eve"), Some(owner))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(eve.access_level, AccessGroupLevel::Allow);
    assert_eq!(eve.friend_state, FriendState::None);
    assert!(eve.tags.is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn resolve_did_reuses_existing_binding() {
    let (mgr, _tmp) = new_test_mgr().await;

    let first = mgr
        .resolve_did("telegram".to_string(), "12345".to_string(), None, None)
        .await
        .unwrap();
    let second = mgr
        .resolve_did("telegram".to_string(), "12345".to_string(), None, None)
        .await
        .unwrap();

    assert_eq!(first, second);

    let contact = mgr.get_contact(first.clone(), None).await.unwrap().unwrap();
    assert_eq!(contact.source, ContactSource::AutoInferred);
    assert_eq!(contact.access_level, AccessGroupLevel::Stranger);
    assert_eq!(contact.bindings.len(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn resolve_did_uses_message_tunnel_endpoint_did_when_hint_is_present() {
    let (mgr, _tmp) = new_test_mgr().await;
    let owner = DID::new("web", "xiaobai.test.buckyos.io");
    let profile_hint = json!({
        "account_type": "user",
        "tunnel_instance_id": "did:web:tg-tunnel.test.buckyos.io",
        "display_id": "@alice",
        "bot_account_id": "@xiaobai_bot"
    });

    let first = mgr
        .resolve_did(
            "telegram".to_string(),
            "alice.id/with:chars".to_string(),
            Some(profile_hint.clone()),
            Some(owner.clone()),
        )
        .await
        .unwrap();
    let second = mgr
        .resolve_did(
            "telegram".to_string(),
            "alice.id/with:chars".to_string(),
            Some(profile_hint),
            Some(owner.clone()),
        )
        .await
        .unwrap();

    assert_eq!(first, second);
    assert_eq!(
        first.to_string(),
        "did:msgtunnel:alice%2Eid%2Fwith%3Achars.user.did%3Aweb%3Atg-tunnel%2Etest%2Ebuckyos%2Eio"
    );

    let contact = mgr
        .get_contact(first.clone(), Some(owner))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(contact.source, ContactSource::AutoInferred);
    assert_eq!(contact.bindings.len(), 1);
    assert_eq!(contact.bindings[0].platform, "telegram");
    assert_eq!(contact.bindings[0].account_id, "alice.id/with:chars");
    assert_eq!(
        contact.bindings[0]
            .meta
            .get("account_type")
            .map(String::as_str),
        Some("user")
    );
    assert_eq!(
        contact.bindings[0]
            .meta
            .get("message_tunnel_did")
            .map(String::as_str),
        Some(first.to_string().as_str())
    );
}

#[tokio::test(flavor = "current_thread")]
async fn message_tunnel_endpoint_did_does_not_override_primary_contact_binding() {
    let (mgr, _tmp) = new_test_mgr().await;
    let owner = DID::new("web", "xiaobai.test.buckyos.io");
    let zone_user_did = DID::new("bns", "alice");

    mgr.upsert_zone_user_contacts(
        vec![ZoneUserContactSeed {
            avatar: None,
            did: zone_user_did.clone(),
            name: "Alice".to_string(),
            note: None,
            bindings: vec![binding("telegram", "12345")],
            tags: vec!["zone_user".to_string()],
        }],
        Some(owner.clone()),
    )
    .await
    .unwrap();

    let primary = mgr
        .resolve_did(
            "telegram".to_string(),
            "12345".to_string(),
            None,
            Some(owner.clone()),
        )
        .await
        .unwrap();
    let endpoint = mgr
        .resolve_did(
            "telegram".to_string(),
            "12345".to_string(),
            Some(json!({
                "account_type": "user",
                "tunnel_instance_id": "did:web:tg-tunnel.test.buckyos.io"
            })),
            Some(owner),
        )
        .await
        .unwrap();

    assert_eq!(primary, zone_user_did);
    assert_eq!(
        endpoint.to_string(),
        "did:msgtunnel:12345.user.did%3Aweb%3Atg-tunnel%2Etest%2Ebuckyos%2Eio"
    );
    assert_ne!(endpoint, zone_user_did);
}

#[tokio::test(flavor = "current_thread")]
async fn temporary_access_expires_and_downgrades() {
    let (mgr, _tmp) = new_test_mgr().await;
    let did = DID::new("bns", "alice-temp");

    mgr.grant_temporary_access(vec![did.clone()], "ctx-a".to_string(), 0, None)
        .await
        .unwrap();

    let decision = mgr
        .check_access_permission(did.clone(), Some("ctx-a".to_string()), None)
        .await
        .unwrap();
    assert_eq!(decision.level, AccessGroupLevel::Stranger);
    assert!(!decision.allow_delivery);
    assert_eq!(decision.target_box, "REQUEST_BOX");
}

#[tokio::test(flavor = "current_thread")]
async fn import_upgrades_shadow_contact() {
    let (mgr, _tmp) = new_test_mgr().await;

    let did = mgr
        .resolve_did("telegram".to_string(), "user-1".to_string(), None, None)
        .await
        .unwrap();

    let report = mgr
        .import_contacts(
            vec![ImportContactEntry {
                name: "Alice".to_string(),
                avatar: None,
                note: Some("friend".to_string()),
                bindings: vec![binding("telegram", "user-1")],
                tags: vec!["vip".to_string()],
            }],
            Some(true),
            None,
        )
        .await
        .unwrap();

    assert_eq!(report.imported, 1);
    assert_eq!(report.upgraded_shadow, 1);

    let contact = mgr.get_contact(did, None).await.unwrap().unwrap();
    assert_eq!(contact.name, "Alice");
    assert_eq!(contact.source, ContactSource::ManualImport);
    assert_eq!(contact.access_level, AccessGroupLevel::Allow);
}

#[tokio::test(flavor = "current_thread")]
async fn merge_contacts_moves_bindings() {
    let (mgr, _tmp) = new_test_mgr().await;

    let target = mgr
        .resolve_did(
            "telegram".to_string(),
            "merge-target".to_string(),
            None,
            None,
        )
        .await
        .unwrap();
    let source = mgr
        .resolve_did(
            "email".to_string(),
            "merge-source@example.com".to_string(),
            None,
            None,
        )
        .await
        .unwrap();

    mgr.grant_temporary_access(vec![source.clone()], "ctx-merge".to_string(), 60, None)
        .await
        .unwrap();

    let merged = mgr
        .merge_contacts(target.clone(), source.clone(), None)
        .await
        .unwrap();

    assert_eq!(merged.did, target);
    assert!(mgr
        .get_contact(source.clone(), None)
        .await
        .unwrap()
        .is_none());

    let resolved = mgr
        .resolve_did(
            "email".to_string(),
            "merge-source@example.com".to_string(),
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!(resolved, target);
}

#[test]
fn parse_msgtunnel_did_round_trips() {
    // Plain numeric id.
    let did = DID::new("msgtunnel", "12345.user.tg-main");
    assert_eq!(
        ContactMgr::parse_msgtunnel_did(&did),
        Some((
            "12345".to_string(),
            "user".to_string(),
            "tg-main".to_string()
        ))
    );

    // Special chars in the account id survive percent encode/decode.
    let encoded = ContactMgr::percent_encode_did_component("bob@example.com");
    let did = DID::new("msgtunnel", &format!("{}.addr.email-main", encoded));
    assert_eq!(
        ContactMgr::parse_msgtunnel_did(&did),
        Some((
            "bob@example.com".to_string(),
            "addr".to_string(),
            "email-main".to_string()
        ))
    );

    // Non-tunnel DIDs are rejected.
    assert!(ContactMgr::parse_msgtunnel_did(&DID::new("bns", "bob")).is_none());
}

#[tokio::test(flavor = "current_thread")]
async fn telegram_endpoint_dids_are_stable_short_id_and_typed() {
    let (mgr, _tmp) = new_test_mgr().await;
    let owner = DID::new("bns", "alice");

    let cases = [
        ("12345", "user", "did:msgtunnel:12345.user.tg-main"),
        (
            "-100123456",
            "group",
            "did:msgtunnel:-100123456.group.tg-main",
        ),
        (
            "-100987654",
            "channel",
            "did:msgtunnel:-100987654.channel.tg-main",
        ),
    ];

    for (account_id, account_type, expected) in cases {
        let hint = json!({ "account_type": account_type, "tunnel_instance_id": "tg-main" });
        let first = mgr
            .resolve_did(
                "telegram".to_string(),
                account_id.to_string(),
                Some(hint.clone()),
                Some(owner.clone()),
            )
            .await
            .unwrap();
        // Stable: same triple resolves to the same DID.
        let second = mgr
            .resolve_did(
                "telegram".to_string(),
                account_id.to_string(),
                Some(hint),
                Some(owner.clone()),
            )
            .await
            .unwrap();
        assert_eq!(first.to_string(), expected);
        assert_eq!(first, second);

        // The typed binding fields are populated.
        let contact = mgr
            .get_contact(first.clone(), Some(owner.clone()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(contact.bindings[0].account_type, account_type);
        assert_eq!(contact.bindings[0].endpoint_did.as_ref(), Some(&first));
        assert_eq!(contact.bindings[0].tunnel_instance_id, "tg-main");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn resolve_target_requires_a_unique_endpoint_binding() {
    let (mgr, _tmp) = new_test_mgr().await;
    let owner = DID::new("bns", "alice");
    let contact_did = DID::new("bns", "bob");

    // Bind one telegram endpoint and one email endpoint to bob.
    let tg_endpoint = mgr
        .resolve_endpoint_did(
            "telegram".to_string(),
            "12345".to_string(),
            "user".to_string(),
            "tg-main".to_string(),
            Some(owner.clone()),
        )
        .await
        .unwrap();
    assert_eq!(tg_endpoint.to_string(), "did:msgtunnel:12345.user.tg-main");

    mgr.upsert_zone_user_contacts(
        vec![ZoneUserContactSeed {
            avatar: None,
            did: contact_did.clone(),
            name: "Bob".to_string(),
            note: None,
            bindings: vec![
                AccountBinding {
                    platform: "telegram".to_string(),
                    account_id: "12345".to_string(),
                    display_id: "@bob".to_string(),
                    tunnel_instance_id: "tg-main".to_string(),
                    account_type: "user".to_string(),
                    endpoint_did: Some(tg_endpoint.clone()),
                    last_active_at: 1,
                    meta: HashMap::new(),
                },
                AccountBinding {
                    platform: "email".to_string(),
                    account_id: "bob@example.com".to_string(),
                    display_id: "bob@example.com".to_string(),
                    tunnel_instance_id: "email-main".to_string(),
                    account_type: "addr".to_string(),
                    endpoint_did: Some(DID::new(
                        "msgtunnel",
                        "bob%40example.com.addr.email-main",
                    )),
                    last_active_at: 1,
                    meta: HashMap::new(),
                },
            ],
            tags: vec!["zone_user".to_string()],
        }],
        Some(owner.clone()),
    )
    .await
    .unwrap();

    // Selector by tunnel_instance_id resolves to the right endpoint DID.
    let resolved = mgr
        .resolve_target(
            contact_did.clone(),
            "tg-main".to_string(),
            Some(owner.clone()),
        )
        .await
        .unwrap();
    assert_eq!(resolved, tg_endpoint);

    // Reverse lookup finds the owning contact.
    let owner_contact = mgr
        .resolve_contact_for_endpoint(tg_endpoint.clone(), Some(owner.clone()))
        .await
        .unwrap();
    assert_eq!(owner_contact, Some(contact_did.clone()));

    // An unknown selector fails — no fallback.
    assert!(mgr
        .resolve_target(
            contact_did.clone(),
            "signal".to_string(),
            Some(owner.clone())
        )
        .await
        .is_err());
}

#[tokio::test(flavor = "current_thread")]
async fn merge_keeps_source_as_resolvable_alias() {
    let (mgr, _tmp) = new_test_mgr().await;

    let target = mgr
        .resolve_did(
            "telegram".to_string(),
            "keep-target".to_string(),
            None,
            None,
        )
        .await
        .unwrap();
    let source = mgr
        .resolve_did(
            "email".to_string(),
            "keep-source@example.com".to_string(),
            None,
            None,
        )
        .await
        .unwrap();

    mgr.merge_contacts(target.clone(), source.clone(), None)
        .await
        .unwrap();

    // The merged-away source DID still resolves to the canonical target.
    let canonical = mgr
        .resolve_canonical_did(source.clone(), None)
        .await
        .unwrap();
    assert_eq!(canonical, target);

    // And it is listed as an alias of the target. A non-merged DID is unchanged.
    let aliases = mgr.list_alias_dids(target.clone(), None).await.unwrap();
    assert!(aliases.contains(&source));
    assert_eq!(
        mgr.resolve_canonical_did(target.clone(), None)
            .await
            .unwrap(),
        target
    );
}

#[tokio::test(flavor = "current_thread")]
async fn group_subscribers_support_paging() {
    let (mgr, _tmp) = new_test_mgr().await;
    let group_id = DID::new("bns", "group-1");

    mgr.set_group_subscribers(
        group_id.clone(),
        vec![
            DID::new("bns", "u1"),
            DID::new("bns", "u2"),
            DID::new("bns", "u2"),
            DID::new("bns", "u3"),
        ],
        None,
    )
    .await
    .unwrap();

    let page = mgr
        .get_group_subscribers(group_id, Some(2), Some(1), None)
        .await
        .unwrap();

    assert_eq!(page.len(), 2);
    assert_eq!(page[0], DID::new("bns", "u2"));
    assert_eq!(page[1], DID::new("bns", "u3"));
}

#[tokio::test(flavor = "current_thread")]
async fn upsert_zone_users_creates_friend_contact() {
    let (mgr, _tmp) = new_test_mgr().await;
    let owner = DID::new("web", "xiaobai.test.buckyos.io");
    let zone_user_did = DID::new("bns", "alice");

    let updated = mgr
        .upsert_zone_user_contacts(
            vec![ZoneUserContactSeed {
                avatar: None,
                did: zone_user_did.clone(),
                name: "Alice".to_string(),
                note: Some("zone profile".to_string()),
                bindings: vec![binding("telegram", "10001")],
                tags: vec!["internal".to_string()],
            }],
            Some(owner.clone()),
        )
        .await
        .unwrap();
    assert_eq!(updated, 1);

    let contact = mgr
        .get_contact(zone_user_did.clone(), Some(owner.clone()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(contact.name, "Alice");
    assert_eq!(contact.source, ContactSource::Shared);
    assert_eq!(contact.access_level, AccessGroupLevel::Allow);
    assert!(contact.tags.iter().any(|tag| tag == "zone_user"));
    assert_eq!(contact.friend_state, FriendState::Friend);

    let resolved = mgr
        .resolve_did(
            "telegram".to_string(),
            "10001".to_string(),
            None,
            Some(owner),
        )
        .await
        .unwrap();
    assert_eq!(resolved, zone_user_did);
}

#[tokio::test(flavor = "current_thread")]
async fn zone_user_sync_sets_and_withdraws_the_avatar() {
    let (mgr, _tmp) = new_test_mgr().await;
    let owner = DID::new("bns", "devtest");
    let member = DID::new("web", "carol.test.buckyos.io");
    let seed = |avatar: Option<&str>| ZoneUserContactSeed {
        avatar: avatar.map(str::to_string),
        did: member.clone(),
        name: "Carol".to_string(),
        note: None,
        bindings: vec![],
        tags: vec![],
    };

    mgr.upsert_zone_user_contacts(vec![seed(Some("data:image/png;base64,AAAA"))], Some(owner.clone()))
        .await
        .unwrap();
    mgr.update_contact(
        member.clone(),
        ContactPatch {
            note: Some("met at the park".to_string()),
            ..Default::default()
        },
        Some(owner.clone()),
    )
    .await
    .unwrap();
    let contact = mgr
        .get_contact(member.clone(), Some(owner.clone()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(contact.avatar.as_deref(), Some("data:image/png;base64,AAAA"));

    mgr.upsert_zone_user_contacts(vec![seed(None)], Some(owner.clone()))
        .await
        .unwrap();
    let contact = mgr
        .get_contact(member.clone(), Some(owner.clone()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(contact.avatar, None);
    assert_eq!(contact.note.as_deref(), Some("met at the park"));
}

#[tokio::test(flavor = "current_thread")]
async fn repeated_zone_user_sync_keeps_the_owners_access_choice() {
    let (mgr, _tmp) = new_test_mgr().await;
    let owner = DID::new("bns", "devtest");
    let member = DID::new("web", "carol.test.buckyos.io");
    let seed = || ZoneUserContactSeed {
        avatar: None,
        did: member.clone(),
        name: "Carol".to_string(),
        note: None,
        bindings: vec![],
        tags: vec![],
    };

    mgr.upsert_zone_user_contacts(vec![seed()], Some(owner.clone()))
        .await
        .unwrap();
    let contact = mgr
        .get_contact(member.clone(), Some(owner.clone()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(contact.access_level, AccessGroupLevel::Allow);

    mgr.update_contact(
        member.clone(),
        ContactPatch {
            access_level: Some(AccessGroupLevel::Stranger),
            ..Default::default()
        },
        Some(owner.clone()),
    )
    .await
    .unwrap();
    mgr.upsert_zone_user_contacts(vec![seed()], Some(owner.clone()))
        .await
        .unwrap();
    let contact = mgr
        .get_contact(member.clone(), Some(owner.clone()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(contact.access_level, AccessGroupLevel::Stranger);
}

#[tokio::test(flavor = "current_thread")]
async fn accepting_an_unknown_sender_creates_the_contact() {
    let (mgr, _tmp) = new_test_mgr().await;
    let owner = DID::new("bns", "devtest");
    let sender = DID::new("web", "carol.test.buckyos.io");

    let contact = mgr
        .update_contact(
            sender.clone(),
            ContactPatch {
                name: Some("Carol".to_string()),
                access_level: Some(AccessGroupLevel::Allow),
                ..Default::default()
            },
            Some(owner.clone()),
        )
        .await
        .unwrap();
    assert_eq!(contact.did, sender);
    assert_eq!(contact.name, "Carol");
    assert_eq!(contact.access_level, AccessGroupLevel::Allow);
    let decision = mgr
        .check_access_permission(sender, None, Some(owner))
        .await
        .unwrap();
    assert!(decision.allow_delivery);
    assert_eq!(decision.level, AccessGroupLevel::Allow);
}
