use super::*;

#[test]
fn a_box_change_is_an_event_of_the_session_and_of_the_owners_sessions() {
    let owner = DID::from_str("did:bns:alice").unwrap();
    let session = MailboxAddress::new(owner.clone(), Some("s-1".into())).unwrap();
    let hex = crate::kevent_segment("did:bns:alice");
    assert_eq!(
        session.box_event_ids(MailboxKind::Inbox),
        vec![format!("/obj/msg-center/owners/{hex}/sessions/s-1/inbox"), format!("/obj/msg-center/owners/{hex}/sessions/inbox")]
    );
    let default = MailboxAddress::new(owner, None).unwrap();
    assert_eq!(default.box_event_ids(MailboxKind::Inbox), vec![format!("/obj/msg-center/owners/{hex}/sessions/inbox")]);
}

#[test]
fn mailbox_address_is_exact_and_requires_the_new_wire_field() {
    let owner = DID::new("bns", "alice");
    let default = MailboxAddress::new(owner.clone(), None).unwrap();
    let a = MailboxAddress::new(owner, Some("session-a".into())).unwrap();
    assert_eq!(
        serde_json::to_value(&default).unwrap(),
        json!("did:bns:alice")
    );
    assert_eq!(
        serde_json::to_value(&a).unwrap(),
        json!("did:bns:alice/session-a")
    );
    let complex = MailboxAddress::new(
        DID::new("web", "example.com%3A8080"),
        Some("审批/a b%*".into()),
    )
    .unwrap();
    assert_eq!(
        complex.to_string(),
        "did:web:example.com%3A8080/%E5%AE%A1%E6%89%B9%2Fa%20b%25%2A"
    );
    assert_eq!(
        MailboxAddress::try_from(complex.to_string()).unwrap(),
        complex
    );
    assert!(MailboxAddress::try_from("did".to_string()).is_err());
    assert!(MailboxAddress::try_from("alice".to_string()).is_err());
    assert_ne!(
        default.resource(MailboxKind::Inbox),
        a.resource(MailboxKind::Inbox)
    );
    assert_eq!(
        serde_json::from_value::<MailboxAddress>(json!(a.to_string())).unwrap(),
        a
    );
    for invalid in [
        "did:bns:alice/",
        "did:bns:alice/../b",
        "did:bns:alice/*",
        "did:bns:alice/a/b",
        "did:bns:alice/a%2fb",
        "did:bns:alice/a?x",
        "did:bns:alice/a b",
    ] {
        assert!(
            serde_json::from_value::<MailboxAddress>(json!(invalid)).is_err(),
            "{invalid}"
        );
    }
    assert!(MsgCenterGetNextReq::from_json(
        json!({"owner":"did:bns:alice", "box_kind":"INBOX"})
    )
    .is_err());
    let req = MsgCenterGetNextReq::from_json(
        json!({"mailbox":"did:bns:alice/session-a", "box_kind":"INBOX"}),
    )
    .unwrap();
    assert_eq!(req.mailbox, a);
}

#[test]
fn build_telegram_ui_session_id_uses_canonical_parts() {
    assert_eq!(
        build_telegram_ui_session_id("lzc_jarvis", 5_397_330_802_i64),
        "tg:lzc_jarvis:5397330802"
    );
}

#[test]
fn build_msg_tunnel_ui_session_id_normalizes_delimiters() {
    assert_eq!(
        build_msg_tunnel_ui_session_id(" tg ", "bot:one", " chat:1 "),
        "tg:bot_one:chat_1"
    );
}

#[test]
fn bucket_declarations_pass_the_install_checks() {
    let decls = msg_center_bucket_decls();
    assert_eq!(
        crate::validate_app_buckets(&decls, Some(MSG_CENTER_STORAGE_QUOTA_MIB)),
        Vec::<String>::new()
    );
    assert!(!crate::validate_app_buckets(&decls, None).is_empty());
    assert!(decls.values().all(|d| d.lifecycle.is_empty()));
}

#[test]
fn schema_v14_scopes_inboxes_and_has_owner_sessions() {
    assert_eq!(MSG_CENTER_RDB_SCHEMA_VERSION, 14);
    for schema in [MSG_CENTER_RDB_SCHEMA_SQLITE, MSG_CENTER_RDB_SCHEMA_POSTGRES] {
        assert!(schema.contains("owner_scope     TEXT NOT NULL"));
        assert!(schema.contains("PRIMARY KEY (scope, owner_scope, idempotency_key)"));
        assert!(schema.contains("CREATE TABLE IF NOT EXISTS msg_tunnel_cursors"));
        assert!(schema.contains("PRIMARY KEY (tunnel_key, cursor_key)"));
        assert!(schema.contains("CREATE TABLE IF NOT EXISTS owner_sessions"));
        assert!(schema.contains("PRIMARY KEY (owner, session_id, state_key)"));
        assert!(schema.contains("CREATE TABLE IF NOT EXISTS msg_jwt_originals"));
        assert!(schema.contains("PRIMARY KEY (owner_key, peer_did, request_id)"));
    }
}

#[test]
fn app_request_rpc_binds_the_session_and_hides_the_stored_submission() {
    let request = MsgCenterGetAppRequestReq::new(
        DID::new("bns", "alice"),
        "notes".into(),
        "doc-1".into(),
        "q-1".into(),
    );
    let send = MsgCenterSendAppRequestReq::new(request, "read this".into(), vec![]);
    let wire = serde_json::to_value(&send).unwrap();
    assert_eq!(
        wire,
        json!({
            "owner":"did:bns:alice", "app_id":"notes", "session_id":"doc-1",
            "request_id":"q-1", "text":"read this"
        })
    );
    assert!(MsgCenterGetAppRequestReq::from_json(wire.clone()).is_err());
    let decoded = MsgCenterSendAppRequestReq::from_json(wire).unwrap();
    assert_eq!(decoded.request.session_id, "doc-1");
    let receipt: AppConversationReply<AppRequestReceipt> = serde_json::from_value(
        json!({"error": "memory_mode_conflict", "retryable": false}),
    ).unwrap();
    assert_eq!(
        receipt,
        AppConversationReply::Error { error: AppConversationError::MemoryModeConflict, retryable: false }
    );
}
