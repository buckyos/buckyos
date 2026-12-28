use crate::msg_box_db::MsgBoxDbMgr;
use crate::msg_center::MessageCenter;
use buckyos_api::{
    DeliveryReportResult, DeliveryState, IngressContext, MailboxKind, MsgCenterHandler,
    ReadReceiptState, RecipientState, SessionDeliveryOverall, SessionMemoryMode,
    SessionMessageDirection,
    TransportKind,
};
use kRPC::RPCContext;
use name_lib::DID;
use ndn_lib::{MsgContent, MsgContentFormat, MsgObjKind, MsgObject, NamedObject};
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use tempfile::{tempdir, TempDir};

static TEST_TIME_SEQ: AtomicU64 = AtomicU64::new(10_000);

fn next_created_at_ms() -> u64 {
    TEST_TIME_SEQ.fetch_add(1, Ordering::SeqCst)
}

async fn new_center(_tag: &str) -> (MessageCenter, TempDir) {
    let tmp = tempdir().unwrap();
    let db_path = tmp.path().join("msg-center.db");
    let db_path = db_path.to_string_lossy().replace('\\', "/");
    let conn = format!("sqlite:///{}?mode=rwc", db_path);
    let center = open_center_at(&conn).await;
    (center, tmp)
}

async fn open_center_at(conn: &str) -> MessageCenter {
    let msg_box_db = MsgBoxDbMgr::open_default_sqlite(&conn).await.unwrap();
    MessageCenter::open_with_db(msg_box_db).await.unwrap()
}

fn make_msg(from: DID, to: Vec<DID>, kind: MsgObjKind) -> MsgObject {
    MsgObject {
        from,
        to,
        kind,
        content: MsgContent {
            format: Some(MsgContentFormat::TextPlain),
            content: "hello".to_string(),
            ..Default::default()
        },
        created_at_ms: next_created_at_ms(),
        ..Default::default()
    }
}

fn ctx() -> RPCContext {
    RPCContext::default()
}

#[tokio::test]
async fn group_rpc_requires_authentication_at_the_service_boundary() {
    use kRPC::{RPCErrors, RPCHandler, RPCRequest};

    let (center, _tmp) = new_center("removed_self_host_group_rpc").await;
    let zone_sync = std::sync::Arc::new(crate::ZoneSync::new(
        center.clone(),
        std::sync::Arc::new(crate::msg_tunnel::DeliveryExecutorMgr::new()),
    ));
    let server = crate::MsgCenterHttpServer::new(center, zone_sync);
    for method in ["group.create", "group.list_by_member", "group.check_access"] {
        let result = server
            .handle_rpc_call(
                RPCRequest::new(method, json!({})),
                "127.0.0.1".parse().unwrap(),
            )
            .await;
        assert!(matches!(result, Err(RPCErrors::NoPermission(_))));
    }
}

#[tokio::test]
async fn cyfs_dispatch_confirms_only_the_current_receiver_and_survives_restart() {
    let (center, tmp) = new_center("cyfs_dispatch").await;
    let sender = DID::new("bns", "sender");
    let alice = DID::new("bns", "alice");
    let bob = DID::new("bns", "bob");
    center.register_local_recipients([alice.clone(), bob.clone()]);
    let msg = make_msg(
        sender.clone(),
        vec![alice.clone(), bob.clone()],
        MsgObjKind::Chat,
    );
    let id = msg.gen_obj_id().0;
    let target = "https://alice.example/inbox";
    let first = center
        .dispatch_to_receiver(msg.clone(), None, alice.clone(), target.into())
        .await
        .unwrap();
    assert_eq!(first.msg_id, id);
    assert_eq!(first.delivered_recipients, vec![alice.clone()]);
    assert!(!first.delivered_recipients.contains(&bob));
    let duplicate = center
        .dispatch_to_receiver(msg.clone(), None, alice.clone(), target.into())
        .await
        .unwrap();
    assert_eq!(duplicate.delivered_recipients, first.delivered_recipients);
    assert!(center
        .query_cyfs_dispatch(&bob.to_string(), target, &id)
        .await
        .unwrap()
        .is_none());
    assert!(center
        .query_cyfs_dispatch(&sender.to_string(), "https://alice.example/other", &id)
        .await
        .unwrap()
        .is_none());
    drop(center);
    let path = tmp
        .path()
        .join("msg-center.db")
        .to_string_lossy()
        .replace('\\', "/");
    let center = open_center_at(&format!("sqlite:///{path}?mode=rwc")).await;
    center.register_local_recipients([alice.clone(), bob.clone()]);
    assert_eq!(
        center
            .query_cyfs_dispatch(&sender.to_string(), target, &id)
            .await
            .unwrap()
            .unwrap()
            .msg_id,
        id
    );
    let second = center
        .dispatch_to_receiver(msg, None, bob.clone(), "https://alice.example/second".into())
        .await
        .unwrap();
    assert_eq!(second.delivered_recipients, vec![bob]);
}

#[tokio::test]
async fn cyfs_dispatch_cached_reports_retry_and_late_failure_cannot_downgrade_accepted() {
    let (center, _tmp) = new_center("cyfs_sender").await;
    let hub = DID::new("bns", "hub");
    center.set_message_hub_did(hub);
    let recipient = DID::new("bns", "remote");
    let msg = make_msg(DID::new("bns", "sender"), vec![recipient], MsgObjKind::Chat);
    let (id, original) = msg.gen_obj_id();
    let post = center.handle_post_send(msg, None, ctx()).await.unwrap();
    let delivery_id = post.deliveries[0].delivery_id.clone();
    let result = ndn_lib::CyfsDispatchResult::new(
        Some(id.clone()),
        "https://remote.example/inbox".into(),
        ndn_lib::CyfsDispatchStatus::Cached,
    );
    let report = crate::cyfs_dispatch::delivery_report(result);
    assert!(!report.ok);
    let pending = center
        .handle_report_delivery(delivery_id.clone(), report.clone(), ctx())
        .await
        .unwrap();
    assert_eq!(pending.state, DeliveryState::Wait);
    assert!(pending.next_retry_at_ms.is_some());
    assert_eq!(pending.envelope.msg_id, id);
    let accepted = center
        .handle_report_delivery(
            delivery_id.clone(),
            DeliveryReportResult {
                ok: true,
                ..Default::default()
            },
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(accepted.state, DeliveryState::Sent);
    let late = center
        .handle_report_delivery(delivery_id, report, ctx())
        .await
        .unwrap();
    assert_eq!(late.state, DeliveryState::Sent);
    assert_eq!(late.delivered_at_ms, accepted.delivered_at_ms);
    assert_eq!(
        ndn_lib::validate_cyfs_dispatch_object(original.as_bytes(), Some(&id.to_string())).unwrap(),
        id
    );
}

#[tokio::test]
async fn cyfs_dispatch_http_rejects_forged_identity_before_receiving() {
    use http_body_util::{BodyExt, Full};
    let (center, _tmp) = new_center("cyfs_auth").await;
    let receiver = DID::new("bns", "alice");
    center.register_local_recipients([receiver]);
    *center.cyfs_dispatch.write().unwrap() = crate::cyfs_dispatch::CyfsDispatchSettings::parse(&json!({
        "cyfs_dispatch": {"target_zone":"alice.example", "accepted_paths":{"/inbox":"did:bns:alice"}}
    })).unwrap();
    let req = http::Request::builder()
        .method("PUT")
        .uri("/inbox")
        .header("host", "alice.example")
        .header("content-type", ndn_lib::CYFS_CONTENT_TYPE_NAMED_OBJECT_JSON)
        .body(
            Full::new(bytes::Bytes::from_static(b"{}"))
                .map_err(|e| match e {})
                .boxed(),
        )
        .unwrap();
    let response = crate::cyfs_dispatch::serve(&center, req).await;
    assert_eq!(response.status(), http::StatusCode::UNAUTHORIZED);
    assert_eq!(
        response.headers()[ndn_lib::CYFS_HEADER_DISPATCH_STATUS],
        "rejected"
    );
}

#[tokio::test]
async fn dispatch_single_chat_goes_to_inbox_and_locking_moves_state() {
    let (center, _tmp) = new_center("dispatch_inbox").await;
    let sender = DID::new("bns", "sender-a");
    let recipient = DID::new("bns", "recipient-a");

    center
        .handle_grant_temporary_access(
            vec![sender.clone()],
            "ctx-inbox".to_string(),
            60,
            Some(recipient.clone()),
            ctx(),
        )
        .await
        .unwrap();

    let msg = make_msg(sender.clone(), vec![recipient.clone()], MsgObjKind::Chat);
    let dispatch = center
        .handle_dispatch(
            msg,
            Some(IngressContext {
                context_id: Some("ctx-inbox".to_string()),
                ..Default::default()
            }),
            None,
            ctx(),
        )
        .await
        .unwrap();

    assert!(dispatch.ok);
    assert_eq!(dispatch.delivered_recipients, vec![recipient.clone()]);

    let inbox = center
        .handle_peek_box(
            buckyos_api::MailboxAddress::new(
                recipient.clone(),
                Some(format!("dm:{}", sender.to_string())),
            )
            .unwrap(),
            MailboxKind::Inbox,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].record.state, RecipientState::Unread);
    // DM records key their session on the peer DID.
    assert_eq!(
        inbox[0].record.session_id.as_deref(),
        Some(format!("dm:{}", sender.to_string()).as_str())
    );

    let next = center
        .handle_get_next(
            buckyos_api::MailboxAddress::new(
                recipient.clone(),
                Some(format!("dm:{}", sender.to_string())),
            )
            .unwrap(),
            MailboxKind::Inbox,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next.record.state, RecipientState::Reading);

    let no_more_unread = center
        .handle_get_next(
            buckyos_api::MailboxAddress::new(recipient, Some(format!("dm:{}", sender.to_string())))
                .unwrap(),
            MailboxKind::Inbox,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert!(no_more_unread.is_none());
}

#[tokio::test]
async fn dispatch_stranger_goes_to_request_box() {
    let (center, _tmp) = new_center("dispatch_request").await;
    let sender = DID::new("bns", "sender-b");
    let recipient = DID::new("bns", "recipient-b");
    let msg = make_msg(sender.clone(), vec![recipient.clone()], MsgObjKind::Chat);

    let dispatch = center
        .handle_dispatch(msg, None, None, ctx())
        .await
        .unwrap();
    assert!(dispatch.ok);
    assert!(dispatch.delivered_recipients.contains(&recipient));

    let inbox = center
        .handle_peek_box(
            buckyos_api::MailboxAddress::new(
                recipient.clone(),
                Some(format!("dm:{}", sender.to_string())),
            )
            .unwrap(),
            MailboxKind::Inbox,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(inbox.len(), 0);

    let request_box = center
        .handle_peek_box(
            buckyos_api::MailboxAddress::new(recipient, Some(format!("dm:{}", sender.to_string())))
                .unwrap(),
            MailboxKind::RequestBox,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(request_box.len(), 1);
    assert_eq!(request_box[0].record.state, RecipientState::Unread);
}

#[tokio::test]
async fn contact_subscribers_do_not_create_or_authorize_hosted_groups() {
    let (center, _tmp) = new_center("unregistered_group").await;
    let group = DID::new("bns", "group-a");
    let reader = DID::new("bns", "reader");
    center
        .handle_set_group_subscribers(group.clone(), vec![reader.clone()], None, ctx())
        .await
        .unwrap();
    let msg = make_msg(reader, vec![group.clone()], MsgObjKind::GroupMsg);
    assert!(matches!(
        center.handle_dispatch(msg, None, None, ctx()).await,
        Err(kRPC::RPCErrors::NoPermission(_))
    ));
    assert!(center.groups.load(&group).await.unwrap().is_none());
}

#[tokio::test]
async fn dispatch_group_message_without_group_target_fails() {
    let (center, _tmp) = new_center("dispatch_group_no_target").await;
    let author = DID::new("bns", "author-empty-group");
    // Legacy group messages used to fall back to `from` when `to` was empty;
    // the frozen model requires from=actor, to=group with no fallback.
    let msg = make_msg(author, Vec::new(), MsgObjKind::GroupMsg);

    let err = center.handle_dispatch(msg, None, None, ctx()).await;
    assert!(err.is_err());
}

#[tokio::test]
async fn unregistered_group_sessions_and_topic_only_group_messages_are_rejected() {
    let (center, _tmp) = new_center("group_routes").await;
    let mut msg = make_msg(
        DID::new("bns", "sender"),
        vec![DID::new("bns", "unknown-group")],
        MsgObjKind::GroupMsg,
    );
    msg.to_session = Some("private".into());
    assert!(center
        .handle_dispatch(msg.clone(), None, None, ctx())
        .await
        .is_err());
    msg.to_session = None;
    msg.thread.topic = Some("private".into());
    assert!(
        matches!(center.handle_dispatch(msg, None, None, ctx()).await, Err(kRPC::RPCErrors::ParseRequestError(reason)) if reason.contains("missing-to-session"))
    );
}

#[tokio::test]
async fn direct_message_topic_is_only_a_hint() {
    let (center, _tmp) = new_center("dm_topic_hint").await;
    let sender = DID::new("bns", "hint-sender");
    let recipient = DID::new("bns", "hint-recipient");
    center
        .handle_grant_temporary_access(
            vec![sender.clone()],
            "ctx-hint".to_string(),
            60,
            Some(recipient.clone()),
            ctx(),
        )
        .await
        .unwrap();
    let mut msg = make_msg(sender.clone(), vec![recipient.clone()], MsgObjKind::Chat);
    msg.thread.topic = Some("not-a-session".into());
    center
        .handle_dispatch(
            msg,
            Some(IngressContext {
                context_id: Some("ctx-hint".to_string()),
                ..Default::default()
            }),
            None,
            ctx(),
        )
        .await
        .unwrap();
    let dm = center
        .handle_peek_box(
            buckyos_api::MailboxAddress::new(
                recipient.clone(),
                Some(format!("dm:{}", sender.to_string())),
            )
            .unwrap(),
            MailboxKind::Inbox,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(dm.len(), 1);
}

#[tokio::test]
async fn invalid_v2_message_objects_are_rejected_at_ingress() {
    let (center, _tmp) = new_center("v2_invalid").await;
    center.set_message_hub_did(DID::new("bns", "hub"));
    let sender = DID::new("bns", "v2-sender");
    let a = DID::new("bns", "v2-a");
    let b = DID::new("bns", "v2-b");

    let mut multi = make_msg(sender.clone(), vec![a.clone(), b.clone()], MsgObjKind::Chat);
    multi.to_session = Some("s".into());
    assert!(center.handle_post_send(multi, None, ctx()).await.is_err());

    // `proof` was removed in v2 and is a reserved key.
    let mut proof = make_msg(sender.clone(), vec![a.clone()], MsgObjKind::Chat);
    proof.meta.insert("proof".into(), json!("proof-001"));
    assert!(center
        .handle_post_send(proof.clone(), None, ctx())
        .await
        .is_err());
    assert!(center
        .handle_dispatch(proof, None, None, ctx())
        .await
        .is_err());

    let mut empty_mentions = make_msg(sender, vec![a], MsgObjKind::Chat);
    empty_mentions.mentions = Some(ndn_lib::MsgMentions::default());
    assert!(center
        .handle_post_send(empty_mentions, None, ctx())
        .await
        .is_err());
}

const JWT_TEST_PRIVATE_KEY: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJBRONAzbwpIOwm0ugIQNyZJrDXxZF7HoPWAZesMedOr\n-----END PRIVATE KEY-----\n";
const JWT_TEST_PUBLIC_X: &str = "T4Quc1L6Ogu4N2tTKOvneV1yYnBcmhP89B_RsuFsJZ8";

#[tokio::test]
async fn cyfs_dispatch_verifies_and_keeps_the_jwt_original_of_a_signed_message() {
    let (center, _tmp) = new_center("cyfs_jwt").await;
    // did:dev embeds its Ed25519 key, so no name resolver is needed.
    let sender = DID::new("dev", JWT_TEST_PUBLIC_X);
    let alice = DID::new("bns", "jwt-alice");
    center.register_local_recipients([alice.clone()]);
    let mut msg = make_msg(sender.clone(), vec![alice.clone()], MsgObjKind::Chat);
    msg.to_session = Some("signed".into());
    msg.nonce = Some(42);
    let id = msg.gen_obj_id().0;
    let key = jsonwebtoken::EncodingKey::from_ed_pem(JWT_TEST_PRIVATE_KEY.as_bytes()).unwrap();
    let jwt = msg
        .to_jwt(&key, &format!("{}#main_key", sender.to_string()))
        .unwrap();

    // Documents come from nowhere: only key-class DIDs resolve.
    center
        .custody
        .set(std::sync::Arc::new(buckyos_api::StaticCustodyResolver::default()));
    let signed = crate::cyfs_dispatch::verify_signed_message_with(&jwt, &center)
        .await
        .unwrap();
    assert_eq!(signed.obj_id, id);
    assert_eq!(signed.msg, msg);

    // The kid must name a key that exists, and one that may sign for `from`.
    let forged = msg.to_jwt(&key, "did:bns:someone-else#main_key").unwrap();
    assert_eq!(
        crate::cyfs_dispatch::verify_signed_message_with(&forged, &center)
            .await
            .unwrap_err()
            .1,
        "unknown-signing-key"
    );
    let other_dev = msg
        .to_jwt(&key, "did:dev:11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo#main_key")
        .unwrap();
    assert_eq!(
        crate::cyfs_dispatch::verify_signed_message_with(&other_dev, &center)
            .await
            .unwrap_err()
            .1,
        "signer-mismatch"
    );
    // A JWT signed by another key does not verify.
    let mut other = msg.clone();
    other.from = DID::new("dev", "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo");
    other.to_session = Some("signed".into());
    let wrong_key = other
        .to_jwt(&key, &format!("{}#main_key", other.from.to_string()))
        .unwrap();
    assert_eq!(
        crate::cyfs_dispatch::verify_signed_message_with(&wrong_key, &center)
            .await
            .unwrap_err()
            .1,
        "invalid-signature"
    );

    let result = center
        .dispatch_to_receiver(
            signed.msg,
            Some(jwt.clone()),
            alice.clone(),
            "https://alice.example/inbox".into(),
        )
        .await
        .unwrap();
    assert_eq!(result.msg_id, id);
    assert_eq!(result.delivered_recipients, vec![alice.clone()]);
    assert_eq!(
        center.msg_box_db.get_msg_jwt(&id).await.unwrap().as_deref(),
        Some(jwt.as_str())
    );
    // An unknown sender lands in the request box, keyed on to_session.
    let requests = center
        .handle_peek_box(
            buckyos_api::MailboxAddress::new(alice, Some("signed".into())).unwrap(),
            MailboxKind::RequestBox,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(requests.len(), 1);
}

#[tokio::test]
async fn post_send_to_endpoint_did_creates_sent_and_delivery_records() {
    let (center, _tmp) = new_center("post_send").await;
    let transport_did = DID::new("bns", "tg-tunnel-box");
    center
        .register_tunnel(
            "tg-main-tunnel".to_string(),
            transport_did.clone(),
            "telegram".to_string(),
        )
        .unwrap();

    let author = DID::new("bns", "author-b");
    // A determined shadow endpoint DID carries its own routing identity.
    let target = DID::new("msgtunnel", "12345.user.tg-main-tunnel");
    let msg = make_msg(author.clone(), vec![target.clone()], MsgObjKind::Chat);

    let post_send = center.handle_post_send(msg, None, ctx()).await.unwrap();
    assert!(post_send.ok);
    assert_eq!(post_send.deliveries.len(), 1);
    assert_eq!(post_send.deliveries[0].transport_did, transport_did);
    assert!(matches!(
        post_send.deliveries[0].transport,
        TransportKind::Tunnel { .. }
    ));

    let sent_box = center
        .handle_peek_box(
            buckyos_api::MailboxAddress::new(author, Some(format!("dm:{}", target.to_string())))
                .unwrap(),
            MailboxKind::Sent,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(sent_box.len(), 1);
    // SENT is send history, not delivery success.
    assert_eq!(sent_box[0].record.state, RecipientState::Read);

    // The executor consumes the DELIVERY_QUEUE: the envelope carries the full
    // address snapshot (decoded from the shadow DID), never guessed later.
    let taken = center
        .handle_get_next_delivery(transport_did.clone(), Some(true), None, ctx())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(taken.record.state, DeliveryState::Sending);
    assert_eq!(taken.record.envelope.target_did, target);
    let snapshot = taken.record.envelope.address.as_ref().unwrap();
    assert_eq!(snapshot.chat_id.as_deref(), Some("12345"));
    assert_eq!(snapshot.platform.as_deref(), Some("telegram"));

    // Queue drained (single record moved to SENDING).
    let empty = center
        .handle_get_next_delivery(transport_did, Some(true), None, ctx())
        .await
        .unwrap();
    assert!(empty.is_none());
}

#[tokio::test]
async fn post_send_to_shareable_did_uses_message_hub_plan() {
    let (center, _tmp) = new_center("post_send_hub").await;
    let hub_did = DID::new("bns", "msg-hub");
    center.set_message_hub_did(hub_did.clone());

    let author = DID::new("bns", "author-hub");
    let target = DID::new("bns", "bob");
    let msg = make_msg(author.clone(), vec![target.clone()], MsgObjKind::Chat);

    let post_send = center.handle_post_send(msg, None, ctx()).await.unwrap();
    assert!(post_send.ok);
    assert_eq!(post_send.deliveries.len(), 1);
    assert_eq!(post_send.deliveries[0].transport_did, hub_did);
    assert_eq!(post_send.deliveries[0].transport, TransportKind::Native);

    let taken = center
        .handle_get_next_delivery(hub_did, Some(true), None, ctx())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(taken.record.envelope.target_did, target);
    assert!(taken.record.envelope.address.is_none());
}

#[tokio::test]
async fn post_send_wakes_the_delivery_pump() {
    let (center, _tmp) = new_center("post_send_wake").await;
    center.set_message_hub_did(DID::new("bns", "msg-hub"));
    let wake = MessageCenter::delivery_queue_wake();
    let wait = std::time::Duration::from_millis(50);
    let _ = tokio::time::timeout(std::time::Duration::ZERO, wake.notified()).await;
    assert!(tokio::time::timeout(wait, wake.notified()).await.is_err());

    let msg = make_msg(
        DID::new("bns", "author-wake"),
        vec![DID::new("bns", "bob")],
        MsgObjKind::Chat,
    );
    assert!(center.handle_post_send(msg, None, ctx()).await.unwrap().ok);
    assert!(tokio::time::timeout(wait, wake.notified()).await.is_ok());
}

#[tokio::test]
async fn post_send_to_shareable_did_fails_without_message_hub() {
    let (center, _tmp) = new_center("post_send_no_hub").await;
    let author = DID::new("bns", "author-c");
    let target = DID::new("bns", "bob");
    let msg = make_msg(author.clone(), vec![target], MsgObjKind::Chat);

    let post_send = center.handle_post_send(msg, None, ctx()).await.unwrap();
    // No registered hub executor and no implicit binding selection: post_send
    // fails with a clear reason instead of routing to a default tunnel.
    assert!(!post_send.ok);
    assert!(post_send.deliveries.is_empty());
    assert!(post_send.reason.is_some());

    // Phase-1 failure keeps the database clean: no SENT record was written.
    let sent_box = center
        .handle_peek_box(
            buckyos_api::MailboxAddress::new(author, None).unwrap(),
            MailboxKind::Sent,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert!(sent_box.is_empty());
}

#[tokio::test]
async fn post_send_to_unknown_tunnel_fails() {
    let (center, _tmp) = new_center("post_send_unknown_tunnel").await;
    let author = DID::new("bns", "author-d");
    // Endpoint DID whose tunnel_instance_id has no registered route.
    let target = DID::new("msgtunnel", "12345.user.ghost-tunnel");
    let msg = make_msg(author.clone(), vec![target], MsgObjKind::Chat);

    let post_send = center.handle_post_send(msg, None, ctx()).await.unwrap();
    assert!(!post_send.ok);
    assert!(post_send.deliveries.is_empty());
}

#[tokio::test]
async fn post_send_rejects_message_without_target() {
    let (center, _tmp) = new_center("post_send_without_target").await;
    let author = DID::new("bns", "author-empty-target");
    let msg = make_msg(author.clone(), Vec::new(), MsgObjKind::Chat);

    let err = center.handle_post_send(msg, None, ctx()).await.unwrap_err();

    assert!(matches!(err, kRPC::RPCErrors::ParseRequestError(_)));
    let sent_box = center
        .handle_peek_box(
            buckyos_api::MailboxAddress::new(author, None).unwrap(),
            MailboxKind::Sent,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert!(sent_box.is_empty());
}

#[tokio::test]
async fn tunnel_registry_rejects_duplicate_instance_id() {
    let (center, _tmp) = new_center("registry_duplicate").await;
    center
        .register_tunnel(
            "tg-main-tunnel".to_string(),
            DID::new("bns", "tg-a"),
            "telegram".to_string(),
        )
        .unwrap();
    // Same instance id again — even with a different transport DID — must fail
    // instead of silently overwriting (shadow DID stability).
    let err = center.register_tunnel(
        "tg-main-tunnel".to_string(),
        DID::new("bns", "tg-b"),
        "telegram".to_string(),
    );
    assert!(err.is_err());

    // After an explicit clear (settings reload) the id can be reused.
    center.clear_tunnel_registry();
    center
        .register_tunnel(
            "tg-main-tunnel".to_string(),
            DID::new("bns", "tg-b"),
            "telegram".to_string(),
        )
        .unwrap();
}

#[tokio::test]
async fn report_delivery_handles_success_and_failure_paths() {
    let (center, _tmp) = new_center("report_delivery").await;
    let transport_did = DID::new("bns", "tg-tunnel-box");
    center
        .register_tunnel(
            "tg-main-tunnel".to_string(),
            transport_did.clone(),
            "telegram".to_string(),
        )
        .unwrap();
    let sender = DID::new("bns", "sender-c");
    let target = DID::new("msgtunnel", "777.user.tg-main-tunnel");

    let fail_msg = make_msg(sender.clone(), vec![target.clone()], MsgObjKind::Chat);
    let fail_post = center
        .handle_post_send(fail_msg, None, ctx())
        .await
        .unwrap();
    let fail_delivery_id = fail_post.deliveries[0].delivery_id.clone();

    let failed_record = center
        .handle_report_delivery(
            fail_delivery_id,
            DeliveryReportResult {
                ok: false,
                error_message: Some("unrecoverable".to_string()),
                retryable: Some(false),
                ..Default::default()
            },
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(failed_record.state, DeliveryState::Dead);
    assert_eq!(failed_record.attempts, 1);
    assert!(failed_record.last_error.is_some());

    let success_msg = make_msg(sender.clone(), vec![target], MsgObjKind::Chat);
    let success_post = center
        .handle_post_send(success_msg, None, ctx())
        .await
        .unwrap();
    let success_delivery_id = success_post.deliveries[0].delivery_id.clone();

    let success_record = center
        .handle_report_delivery(
            success_delivery_id,
            DeliveryReportResult {
                ok: true,
                external_msg_id: Some("ext-1".to_string()),
                ..Default::default()
            },
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(success_record.state, DeliveryState::Sent);
    assert_eq!(success_record.external_msg_id, Some("ext-1".to_string()));
}

#[tokio::test]
async fn retryable_failure_requeues_with_backoff() {
    let (center, _tmp) = new_center("report_retry").await;
    let transport_did = DID::new("bns", "tg-retry");
    center
        .register_tunnel(
            "tg-retry-tunnel".to_string(),
            transport_did.clone(),
            "telegram".to_string(),
        )
        .unwrap();
    let sender = DID::new("bns", "sender-retry");
    let target = DID::new("msgtunnel", "42.user.tg-retry-tunnel");
    let msg = make_msg(sender.clone(), vec![target], MsgObjKind::Chat);
    let post = center.handle_post_send(msg, None, ctx()).await.unwrap();
    let delivery_id = post.deliveries[0].delivery_id.clone();

    let retried = center
        .handle_report_delivery(
            delivery_id.clone(),
            DeliveryReportResult {
                ok: false,
                error_message: Some("HTTP 429".to_string()),
                retryable: Some(true),
                retry_after_ms: Some(60_000),
                ..Default::default()
            },
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(retried.state, DeliveryState::Wait);
    assert!(retried.next_retry_at_ms.is_some());

    // The retry is not due yet, so the executor gets nothing.
    let not_due = center
        .handle_get_next_delivery(transport_did, Some(true), None, ctx())
        .await
        .unwrap();
    assert!(not_due.is_none());
}

#[tokio::test]
async fn update_record_state_checks_transition_rules() {
    let (center, _tmp) = new_center("update_state").await;
    let sender = DID::new("bns", "sender-d");
    let recipient = DID::new("bns", "recipient-d");

    center
        .handle_grant_temporary_access(
            vec![sender.clone()],
            "ctx-state".to_string(),
            60,
            Some(recipient.clone()),
            ctx(),
        )
        .await
        .unwrap();

    let msg = make_msg(sender.clone(), vec![recipient.clone()], MsgObjKind::Chat);
    center
        .handle_dispatch(
            msg,
            Some(IngressContext {
                context_id: Some("ctx-state".to_string()),
                ..Default::default()
            }),
            None,
            ctx(),
        )
        .await
        .unwrap();

    let inbox = center
        .handle_peek_box(
            buckyos_api::MailboxAddress::new(recipient, Some(format!("dm:{}", sender.to_string())))
                .unwrap(),
            MailboxKind::Inbox,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap();
    let record_id = inbox[0].record.record_id.clone();

    let updated = center
        .handle_update_record_state(record_id.clone(), RecipientState::Read, ctx())
        .await
        .unwrap();
    assert_eq!(updated.state, RecipientState::Read);

    // READ can go back to READING but never directly to UNREAD.
    let invalid = center
        .handle_update_record_state(record_id, RecipientState::Unread, ctx())
        .await;
    assert!(invalid.is_err());
}

#[tokio::test]
async fn dispatch_replay_preserves_existing_recipient_state() {
    let (center, _tmp) = new_center("replay_state").await;
    let sender = DID::new("bns", "sender-replay-state");
    let recipient = DID::new("bns", "recipient-replay-state");
    let context_id = "ctx-replay-state".to_string();

    center
        .handle_grant_temporary_access(
            vec![sender.clone()],
            context_id.clone(),
            60,
            Some(recipient.clone()),
            ctx(),
        )
        .await
        .unwrap();

    let msg = make_msg(sender.clone(), vec![recipient.clone()], MsgObjKind::Chat);
    let ingress = IngressContext {
        context_id: Some(context_id),
        ..Default::default()
    };
    center
        .handle_dispatch(
            msg.clone(),
            Some(ingress.clone()),
            Some("replay-state-a".to_string()),
            ctx(),
        )
        .await
        .unwrap();
    let inbox = center
        .handle_peek_box(
            buckyos_api::MailboxAddress::new(
                recipient.clone(),
                Some(format!("dm:{}", sender.to_string())),
            )
            .unwrap(),
            MailboxKind::Inbox,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap();
    let record_id = inbox[0].record.record_id.clone();

    center
        .handle_update_record_state(record_id.clone(), RecipientState::Read, ctx())
        .await
        .unwrap();
    center
        .handle_dispatch(
            msg.clone(),
            Some(ingress.clone()),
            Some("replay-state-b".to_string()),
            ctx(),
        )
        .await
        .unwrap();
    let record = center
        .handle_peek_box(
            buckyos_api::MailboxAddress::new(
                recipient.clone(),
                Some(format!("dm:{}", sender.to_string())),
            )
            .unwrap(),
            MailboxKind::Inbox,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(record[0].record.state, RecipientState::Read);

    center
        .handle_update_record_state(record_id.clone(), RecipientState::Archived, ctx())
        .await
        .unwrap();
    center
        .handle_dispatch(msg.clone(), Some(ingress.clone()), None, ctx())
        .await
        .unwrap();
    let record = center
        .handle_peek_box(
            buckyos_api::MailboxAddress::new(
                recipient.clone(),
                Some(format!("dm:{}", sender.to_string())),
            )
            .unwrap(),
            MailboxKind::Inbox,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(record[0].record.state, RecipientState::Archived);

    center
        .handle_update_record_state(record_id, RecipientState::Deleted, ctx())
        .await
        .unwrap();
    center
        .handle_dispatch(msg, Some(ingress), None, ctx())
        .await
        .unwrap();
    let record = center
        .handle_peek_box(
            buckyos_api::MailboxAddress::new(recipient, Some(format!("dm:{}", sender.to_string())))
                .unwrap(),
            MailboxKind::Inbox,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(record[0].record.state, RecipientState::Deleted);
}

#[tokio::test]
async fn update_record_session_sets_session_id() {
    let (center, _tmp) = new_center("update_record_session").await;
    let sender = DID::new("bns", "sender-ui-session");
    let recipient = DID::new("bns", "recipient-ui-session");

    center
        .handle_grant_temporary_access(
            vec![sender.clone()],
            "ctx-ui-session".to_string(),
            60,
            Some(recipient.clone()),
            ctx(),
        )
        .await
        .unwrap();

    let msg = make_msg(sender.clone(), vec![recipient.clone()], MsgObjKind::Chat);
    center
        .handle_dispatch(
            msg,
            Some(IngressContext {
                context_id: Some("ctx-ui-session".to_string()),
                ..Default::default()
            }),
            None,
            ctx(),
        )
        .await
        .unwrap();

    let inbox = center
        .handle_peek_box(
            buckyos_api::MailboxAddress::new(recipient, Some(format!("dm:{}", sender.to_string())))
                .unwrap(),
            MailboxKind::Inbox,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap();
    let record_id = inbox[0].record.record_id.clone();

    let updated = center
        .handle_update_record_session(record_id.clone(), "ui-session-record".to_string(), ctx())
        .await
        .unwrap();
    assert_eq!(updated.session_id.as_deref(), Some("ui-session-record"));

    let loaded = center
        .handle_get_record(record_id, None, ctx())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        loaded.record.session_id.as_deref(),
        Some("ui-session-record")
    );
}

#[tokio::test]
async fn ui_session_state_is_key_value_state() {
    let (center, _tmp) = new_center("ui_session_state").await;

    let first = center
        .handle_update_ui_session_state(
            "ui-session-1".to_string(),
            "typing".to_string(),
            json!({"active": true, "source": "telegram"}),
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(first.session_id, "ui-session-1");
    assert_eq!(first.key, "typing");
    assert_eq!(first.value["active"], true);

    let updated = center
        .handle_update_ui_session_state(
            " ui-session-1 ".to_string(),
            " typing ".to_string(),
            json!({"active": false}),
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(updated.value["active"], false);
    assert!(updated.updated_at_ms >= first.updated_at_ms);

    let loaded = center
        .handle_get_ui_session_state("ui-session-1".to_string(), "typing".to_string(), ctx())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(loaded.value, json!({"active": false}));

    center
        .handle_update_ui_session_state(
            "ui-session-1".to_string(),
            "status".to_string(),
            json!("ready"),
            ctx(),
        )
        .await
        .unwrap();
    let listed = center
        .handle_list_ui_session_state("ui-session-1".to_string(), ctx())
        .await
        .unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].key, "status");
    assert_eq!(listed[1].key, "typing");

    let empty_session = center
        .handle_update_ui_session_state(" ".to_string(), "typing".to_string(), json!(true), ctx())
        .await;
    assert!(empty_session.is_err());
}

#[tokio::test]
async fn list_box_by_time_supports_pagination() {
    let (center, _tmp) = new_center("list_pagination").await;
    let sender = DID::new("bns", "sender-e");
    let recipient = DID::new("bns", "recipient-e");

    center
        .handle_grant_temporary_access(
            vec![sender.clone()],
            "ctx-page".to_string(),
            60,
            Some(recipient.clone()),
            ctx(),
        )
        .await
        .unwrap();

    let first_msg = make_msg(sender.clone(), vec![recipient.clone()], MsgObjKind::Chat);
    let second_msg = make_msg(sender.clone(), vec![recipient.clone()], MsgObjKind::Chat);
    center
        .handle_dispatch(
            first_msg,
            Some(IngressContext {
                context_id: Some("ctx-page".to_string()),
                ..Default::default()
            }),
            None,
            ctx(),
        )
        .await
        .unwrap();
    center
        .handle_dispatch(
            second_msg,
            Some(IngressContext {
                context_id: Some("ctx-page".to_string()),
                ..Default::default()
            }),
            None,
            ctx(),
        )
        .await
        .unwrap();

    let page_1 = center
        .handle_list_box_by_time(
            buckyos_api::MailboxAddress::new(
                recipient.clone(),
                Some(format!("dm:{}", sender.to_string())),
            )
            .unwrap(),
            MailboxKind::Inbox,
            None,
            Some(1),
            None,
            None,
            Some(true),
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(page_1.items.len(), 1);
    assert!(page_1.next_cursor_sort_key.is_some());
    assert!(page_1.next_cursor_record_id.is_some());

    let page_2 = center
        .handle_list_box_by_time(
            buckyos_api::MailboxAddress::new(recipient, Some(format!("dm:{}", sender.to_string())))
                .unwrap(),
            MailboxKind::Inbox,
            None,
            Some(1),
            page_1.next_cursor_sort_key,
            page_1.next_cursor_record_id,
            Some(true),
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(page_2.items.len(), 1);
}

#[tokio::test]
async fn session_projection_merges_directions_and_aggregates_delivery() {
    let (center, _tmp) = new_center("session_projection").await;
    let transport_did = DID::new("bns", "tg-session-tunnel");
    center
        .register_tunnel(
            "tg-main-tunnel".to_string(),
            transport_did.clone(),
            "telegram".to_string(),
        )
        .unwrap();

    let owner = DID::new("bns", "alice");
    let peer = DID::new("msgtunnel", "999.user.tg-main-tunnel");

    // Outbound: post_send writes SENT + one delivery record.
    let out_msg = make_msg(owner.clone(), vec![peer.clone()], MsgObjKind::Chat);
    let post = center.handle_post_send(out_msg, None, ctx()).await.unwrap();
    assert!(post.ok);
    let delivery_id = post.deliveries[0].delivery_id.clone();

    // Inbound reply from the same peer endpoint (allowed via temporary grant).
    center
        .handle_grant_temporary_access(
            vec![peer.clone()],
            "ctx-session".to_string(),
            60,
            Some(owner.clone()),
            ctx(),
        )
        .await
        .unwrap();
    let in_msg = make_msg(peer.clone(), vec![owner.clone()], MsgObjKind::Chat);
    center
        .handle_dispatch(
            in_msg,
            Some(IngressContext {
                context_id: Some("ctx-session".to_string()),
                ..Default::default()
            }),
            None,
            ctx(),
        )
        .await
        .unwrap();

    // Both directions land in the same peer-keyed session.
    let session_id = format!("dm:{}", peer.to_string());
    let sessions = center
        .handle_list_sessions(owner.clone(), None, None, None, None, None, None, ctx())
        .await
        .unwrap();
    assert_eq!(sessions.items.len(), 1);
    assert_eq!(sessions.items[0].session_id, session_id);
    assert_eq!(sessions.items[0].unread_count, 1);

    let timeline = center
        .handle_list_session(
            owner.clone(),
            session_id.clone(),
            None,
            None,
            None,
            Some(false),
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(timeline.items.len(), 2);
    let out_item = timeline
        .items
        .iter()
        .find(|item| item.direction == SessionMessageDirection::Out)
        .unwrap();
    let in_item = timeline
        .items
        .iter()
        .find(|item| item.direction == SessionMessageDirection::In)
        .unwrap();
    assert_eq!(in_item.recipient_state, Some(RecipientState::Unread));
    let delivery = out_item.delivery.as_ref().unwrap();
    assert_eq!(delivery.overall, SessionDeliveryOverall::Sending);
    assert_eq!(delivery.per_target.len(), 1);
    assert_eq!(delivery.per_target[0].state, DeliveryState::Wait);

    // Transport accepted → the aggregated view flips to delivered.
    center
        .handle_report_delivery(
            delivery_id,
            DeliveryReportResult {
                ok: true,
                external_msg_id: Some("tg-msg-1".to_string()),
                ..Default::default()
            },
            ctx(),
        )
        .await
        .unwrap();

    let timeline = center
        .handle_list_session(
            owner,
            session_id,
            None,
            None,
            None,
            Some(false),
            None,
            ctx(),
        )
        .await
        .unwrap();
    let out_item = timeline
        .items
        .iter()
        .find(|item| item.direction == SessionMessageDirection::Out)
        .unwrap();
    let delivery = out_item.delivery.as_ref().unwrap();
    assert_eq!(delivery.overall, SessionDeliveryOverall::Delivered);
    assert_eq!(delivery.per_target[0].state, DeliveryState::Sent);
}

#[tokio::test]
async fn direct_message_receipt_can_be_set_and_queried() {
    let (center, _tmp) = new_center("read_receipt").await;
    let group = DID::new("bns", "group-b");
    let author = DID::new("bns", "author-b");
    let reader = DID::new("bns", "reader-b");
    let msg = make_msg(author, vec![group.clone()], MsgObjKind::Chat);
    let msg_id = msg.gen_obj_id().0;

    center
        .handle_dispatch(msg, None, None, ctx())
        .await
        .unwrap();

    let receipt = center
        .handle_set_read_state(
            group.clone(),
            msg_id.clone(),
            reader.clone(),
            ReadReceiptState::Reading,
            Some("processing".to_string()),
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(receipt.reader, reader);
    assert_eq!(receipt.status, ReadReceiptState::Reading);

    let receipts = center
        .handle_list_read_receipts(msg_id, Some(group), None, Some(10), Some(0), ctx())
        .await
        .unwrap();
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].status, ReadReceiptState::Reading);
}

#[tokio::test]
async fn idempotency_key_prevents_duplicate_records() {
    let (center, _tmp) = new_center("idempotency").await;
    let transport_did = DID::new("bns", "tg-tunnel-box");
    center
        .register_tunnel(
            "tg-main-tunnel".to_string(),
            transport_did.clone(),
            "telegram".to_string(),
        )
        .unwrap();
    let sender = DID::new("bns", "sender-f");
    let recipient = DID::new("bns", "recipient-f");
    let endpoint_target = DID::new("msgtunnel", "888.user.tg-main-tunnel");

    center
        .handle_grant_temporary_access(
            vec![sender.clone()],
            "ctx-idem".to_string(),
            60,
            Some(recipient.clone()),
            ctx(),
        )
        .await
        .unwrap();

    let dispatch_msg = make_msg(sender.clone(), vec![recipient.clone()], MsgObjKind::Chat);
    let first_dispatch = center
        .handle_dispatch(
            dispatch_msg.clone(),
            Some(IngressContext {
                context_id: Some("ctx-idem".to_string()),
                ..Default::default()
            }),
            Some("dispatch-idempotent-key".to_string()),
            ctx(),
        )
        .await
        .unwrap();
    let second_dispatch = center
        .handle_dispatch(
            dispatch_msg,
            Some(IngressContext {
                context_id: Some("ctx-idem".to_string()),
                ..Default::default()
            }),
            Some("dispatch-idempotent-key".to_string()),
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(first_dispatch.msg_id, second_dispatch.msg_id);

    let inbox = center
        .handle_peek_box(
            buckyos_api::MailboxAddress::new(
                recipient.clone(),
                Some(format!("dm:{}", sender.to_string())),
            )
            .unwrap(),
            MailboxKind::Inbox,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(inbox.len(), 1);

    let send_msg = make_msg(sender.clone(), vec![endpoint_target], MsgObjKind::Chat);
    let first_post = center
        .handle_post_send(
            send_msg.clone(),
            Some("post-idempotent-key".to_string()),
            ctx(),
        )
        .await
        .unwrap();
    let second_post = center
        .handle_post_send(send_msg, Some("post-idempotent-key".to_string()), ctx())
        .await
        .unwrap();
    assert_eq!(first_post.deliveries.len(), 1);
    assert_eq!(first_post.deliveries, second_post.deliveries);

    // Exactly one delivery record exists for the duplicate submission.
    let taken = center
        .handle_get_next_delivery(transport_did.clone(), Some(true), None, ctx())
        .await
        .unwrap();
    assert!(taken.is_some());
    let empty = center
        .handle_get_next_delivery(transport_did, Some(true), None, ctx())
        .await
        .unwrap();
    assert!(empty.is_none());
}

#[tokio::test]
async fn idempotency_key_survives_message_center_restart() {
    let tmp = tempdir().unwrap();
    let db_path = tmp.path().join("msg-center.db");
    let db_path = db_path.to_string_lossy().replace('\\', "/");
    let conn = format!("sqlite:///{}?mode=rwc", db_path);
    let first_center = open_center_at(&conn).await;
    let sender = DID::new("bns", "sender-g");
    let recipient = DID::new("bns", "recipient-g");

    first_center
        .handle_grant_temporary_access(
            vec![sender.clone()],
            "ctx-persist-idem".to_string(),
            60,
            Some(recipient.clone()),
            ctx(),
        )
        .await
        .unwrap();

    let msg = make_msg(sender.clone(), vec![recipient.clone()], MsgObjKind::Chat);
    let first_dispatch = first_center
        .handle_dispatch(
            msg.clone(),
            Some(IngressContext {
                context_id: Some("ctx-persist-idem".to_string()),
                ..Default::default()
            }),
            Some("dispatch-persisted-key".to_string()),
            ctx(),
        )
        .await
        .unwrap();
    assert!(first_dispatch.ok);
    drop(first_center);

    let second_center = open_center_at(&conn).await;
    let second_dispatch = second_center
        .handle_dispatch(
            msg,
            Some(IngressContext {
                context_id: Some("ctx-persist-idem".to_string()),
                ..Default::default()
            }),
            Some("dispatch-persisted-key".to_string()),
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(first_dispatch, second_dispatch);

    let inbox = second_center
        .handle_peek_box(
            buckyos_api::MailboxAddress::new(recipient, Some(format!("dm:{}", sender.to_string())))
                .unwrap(),
            MailboxKind::Inbox,
            None,
            None,
            None,
            ctx(),
        )
        .await
        .unwrap();
    assert_eq!(inbox.len(), 1);
}

#[tokio::test]
async fn idempotency_key_is_isolated_by_message_owner() {
    let (center, _tmp) = new_center("idempotency_owner_scope").await;
    let transport_did = DID::new("bns", "tg-owner-scope-tunnel");
    center
        .register_tunnel(
            "tg-owner-scope".to_string(),
            transport_did.clone(),
            "telegram".to_string(),
        )
        .unwrap();
    let target = DID::new("msgtunnel", "888.user.tg-owner-scope");
    let first = center
        .handle_post_send(
            make_msg(
                DID::new("bns", "owner-scope-a"),
                vec![target.clone()],
                MsgObjKind::Chat,
            ),
            Some("shared-caller-key".to_string()),
            ctx(),
        )
        .await
        .unwrap();
    let second = center
        .handle_post_send(
            make_msg(
                DID::new("bns", "owner-scope-b"),
                vec![target],
                MsgObjKind::Chat,
            ),
            Some("shared-caller-key".to_string()),
            ctx(),
        )
        .await
        .unwrap();

    assert_ne!(first.msg_id, second.msg_id);
    assert_ne!(first.deliveries, second.deliveries);
    let first_delivery = center
        .handle_get_next_delivery(transport_did.clone(), Some(true), None, ctx())
        .await
        .unwrap();
    let second_delivery = center
        .handle_get_next_delivery(transport_did, Some(true), None, ctx())
        .await
        .unwrap();
    assert!(first_delivery.is_some());
    assert!(second_delivery.is_some());
}

#[test]
fn telegram_retention_bucket_uses_bot_and_chat_not_sender() {
    let msg = make_msg(
        DID::new("bns", "external-sender"),
        vec![DID::new("bns", "recipient")],
        MsgObjKind::Chat,
    );
    let ingress = |sender: &str, bot: &str| IngressContext {
        transport_did: Some(DID::new("bns", "tg-retention-tunnel")),
        platform: Some("telegram".to_string()),
        chat_id: Some("-100123".to_string()),
        source_account_id: Some(sender.to_string()),
        extra: Some(json!({"tunnel_account_id": bot})),
        ..Default::default()
    };

    let first = MessageCenter::dispatch_idempotency_retention_key(
        &msg,
        Some(&ingress("telegram-user-1", "@zone_bot")),
    );
    let second = MessageCenter::dispatch_idempotency_retention_key(
        &msg,
        Some(&ingress("telegram-user-2", "@zone_bot")),
    );
    let other_bot = MessageCenter::dispatch_idempotency_retention_key(
        &msg,
        Some(&ingress("telegram-user-1", "@other_bot")),
    );

    assert_eq!(first, second);
    assert_ne!(first, other_bot);
}

// ---------------------------------------------------------------------------
// Owner-scoped session lifecycle, activity ordering, registration, auth.
// ---------------------------------------------------------------------------

mod owner_session_tests {
    use super::*;
    use crate::owner_session::{SessionTokenVerifier, ZoneAgentInfo};
    use buckyos_api::{
        bind_token_principal_kind, bind_token_target, AuthTarget, MsgCenterCreateSessionReq,
        SessionLifecycle, SessionListLifecycleFilter, SessionListOrder, SystemServiceId,
        TokenPrincipalKind, TokenUse, VERIFY_HUB_UNIQUE_ID,
    };
    use jsonwebtoken::{DecodingKey, EncodingKey};
    use kRPC::{RPCErrors, RPCSessionToken, RPCSessionTokenType};
    use std::collections::HashMap;
    use std::sync::Arc;

    fn chat_at(from: &DID, to: Vec<DID>, text: &str, created_at_ms: u64) -> MsgObject {
        let mut msg = make_msg(from.clone(), to, MsgObjKind::Chat);
        msg.created_at_ms = created_at_ms;
        msg.content.content = text.to_string();
        msg
    }

    async fn grant(center: &MessageCenter, peer: &DID, owner: &DID, context: &str) {
        center
            .handle_grant_temporary_access(
                vec![peer.clone()],
                context.to_string(),
                3600,
                Some(owner.clone()),
                ctx(),
            )
            .await
            .unwrap();
    }

    async fn inbound(center: &MessageCenter, msg: MsgObject, context: &str, key: &str) {
        center
            .handle_dispatch(
                msg,
                Some(IngressContext {
                    context_id: Some(context.to_string()),
                    ..Default::default()
                }),
                Some(key.to_string()),
                ctx(),
            )
            .await
            .unwrap();
    }

    async fn list(
        center: &MessageCenter,
        owner: &DID,
        lifecycle: SessionListLifecycleFilter,
        order: SessionListOrder,
        limit: Option<usize>,
        cursor: Option<(u64, String)>,
    ) -> buckyos_api::SessionSummaryPage {
        let (cursor_value, cursor_session) = match cursor {
            Some((value, id)) => (Some(value), Some(id)),
            None => (None, None),
        };
        center
            .handle_list_sessions(
                owner.clone(),
                limit,
                cursor_value,
                cursor_session,
                Some(false),
                Some(lifecycle),
                Some(order),
                ctx(),
            )
            .await
            .unwrap()
    }

    async fn timeline_len(center: &MessageCenter, owner: &DID, session_id: &str) -> usize {
        center
            .handle_list_session(
                owner.clone(),
                session_id.to_string(),
                None,
                None,
                None,
                Some(false),
                Some(false),
                ctx(),
            )
            .await
            .unwrap()
            .items
            .len()
    }

    #[tokio::test]
    async fn lifecycle_archive_restore_delete_and_watermark() {
        let (center, _tmp) = new_center("lifecycle").await;
        let owner = DID::new("bns", "lc-owner");
        let other = DID::new("bns", "lc-other");
        let peer = DID::new("bns", "lc-peer");
        grant(&center, &peer, &owner, "lc").await;
        grant(&center, &peer, &other, "lc").await;
        let session_id = format!("dm:{}", peer.to_string());

        let msg1 = chat_at(&peer, vec![owner.clone(), other.clone()], "one", 2_000_000);
        inbound(&center, msg1.clone(), "lc", "lc-1").await;
        let active = list(
            &center,
            &owner,
            SessionListLifecycleFilter::Active,
            SessionListOrder::Activity,
            None,
            None,
        )
        .await;
        assert_eq!(active.items.len(), 1);
        assert_eq!(active.items[0].session_id, session_id);
        assert_eq!(active.items[0].unread_count, 1);
        assert_eq!(active.items[0].last_activity_ms, 2_000_000);
        assert_eq!(active.items[0].lifecycle, SessionLifecycle::Active);

        // Archive keeps the per-record read state and the unread count.
        let archived = center
            .handle_archive_session(owner.clone(), session_id.clone(), ctx())
            .await
            .unwrap();
        assert_eq!(archived.lifecycle, SessionLifecycle::Archived);
        assert!(archived.archived_at_ms.is_some());
        assert!(list(
            &center,
            &owner,
            SessionListLifecycleFilter::Active,
            SessionListOrder::Activity,
            None,
            None
        )
        .await
        .items
        .is_empty());
        let archived_list = list(
            &center,
            &owner,
            SessionListLifecycleFilter::Archived,
            SessionListOrder::Activity,
            None,
            None,
        )
        .await;
        assert_eq!(archived_list.items.len(), 1);
        assert_eq!(archived_list.items[0].unread_count, 1);
        assert_eq!(archived_list.items[0].lifecycle, SessionLifecycle::Archived);
        // Idempotent repeat.
        center
            .handle_archive_session(owner.clone(), session_id.clone(), ctx())
            .await
            .unwrap();

        // Restore keeps history and activity time.
        let restored = center
            .handle_restore_session(owner.clone(), session_id.clone(), ctx())
            .await
            .unwrap();
        assert_eq!(restored.lifecycle, SessionLifecycle::Active);
        let active = list(
            &center,
            &owner,
            SessionListLifecycleFilter::Active,
            SessionListOrder::Activity,
            None,
            None,
        )
        .await;
        assert_eq!(active.items.len(), 1);
        assert_eq!(active.items[0].last_activity_ms, 2_000_000);
        assert_eq!(timeline_len(&center, &owner, &session_id).await, 1);

        // Archive again: a read-state change must not re-activate, an event
        // message must not re-activate, a new chat message must.
        center
            .handle_archive_session(owner.clone(), session_id.clone(), ctx())
            .await
            .unwrap();
        let record_id = center
            .handle_list_session(
                owner.clone(),
                session_id.clone(),
                None,
                None,
                None,
                None,
                None,
                ctx(),
            )
            .await
            .unwrap()
            .items[0]
            .record_id
            .clone();
        center
            .handle_update_record_state(record_id, RecipientState::Read, ctx())
            .await
            .unwrap();
        assert!(list(
            &center,
            &owner,
            SessionListLifecycleFilter::Active,
            SessionListOrder::Activity,
            None,
            None
        )
        .await
        .items
        .is_empty());
        let mut event = chat_at(&peer, vec![owner.clone()], "log", 2_000_500);
        event.kind = MsgObjKind::Event;
        event.to_session = Some(session_id.clone());
        inbound(&center, event, "lc", "lc-event").await;
        assert!(list(
            &center,
            &owner,
            SessionListLifecycleFilter::Active,
            SessionListOrder::Activity,
            None,
            None
        )
        .await
        .items
        .is_empty());
        let msg2 = chat_at(&peer, vec![owner.clone()], "two", 2_001_000);
        inbound(&center, msg2, "lc", "lc-2").await;
        let active = list(
            &center,
            &owner,
            SessionListLifecycleFilter::Active,
            SessionListOrder::Activity,
            None,
            None,
        )
        .await;
        assert_eq!(active.items.len(), 1);
        assert_eq!(active.items[0].lifecycle, SessionLifecycle::Active);
        assert_eq!(active.items[0].unread_count, 2);
        assert_eq!(active.items[0].last_activity_ms, 2_001_000);
        assert_eq!(timeline_len(&center, &owner, &session_id).await, 3);

        // Delete: only this owner's visibility changes.
        let deleted = center
            .handle_delete_session(owner.clone(), session_id.clone(), ctx())
            .await
            .unwrap();
        assert!(deleted.delete_watermark_sort_key.unwrap() >= 2_001_000);
        assert!(!deleted.registered);
        assert!(list(
            &center,
            &owner,
            SessionListLifecycleFilter::All,
            SessionListOrder::Activity,
            None,
            None
        )
        .await
        .items
        .is_empty());
        assert_eq!(timeline_len(&center, &owner, &session_id).await, 0);
        let others = list(
            &center,
            &other,
            SessionListLifecycleFilter::Active,
            SessionListOrder::Activity,
            None,
            None,
        )
        .await;
        assert_eq!(others.items.len(), 1);
        assert_eq!(timeline_len(&center, &other, &session_id).await, 1);

        // Replaying the deleted message does not resurrect it.
        inbound(&center, msg1, "lc", "lc-replay").await;
        assert!(list(
            &center,
            &owner,
            SessionListLifecycleFilter::All,
            SessionListOrder::Activity,
            None,
            None
        )
        .await
        .items
        .is_empty());
        assert_eq!(timeline_len(&center, &owner, &session_id).await, 0);

        // A genuinely new message forms a fresh visible history.
        let watermark = deleted.delete_watermark_sort_key.unwrap();
        let msg3 = chat_at(&peer, vec![owner.clone()], "three", watermark + 10);
        inbound(&center, msg3, "lc", "lc-3").await;
        let active = list(
            &center,
            &owner,
            SessionListLifecycleFilter::Active,
            SessionListOrder::Activity,
            None,
            None,
        )
        .await;
        assert_eq!(active.items.len(), 1);
        assert_eq!(active.items[0].unread_count, 1);
        // Its sender stamped it ahead of this node: it sorts at its arrival,
        // still past the watermark.
        let activity = active.items[0].last_activity_ms;
        assert!(activity > watermark && activity <= watermark + 10, "{activity}");
        assert_eq!(timeline_len(&center, &owner, &session_id).await, 1);
    }

    #[tokio::test]
    async fn activity_order_ignores_read_state_and_events_and_pages_consistently() {
        let (center, _tmp) = new_center("activity").await;
        let owner = DID::new("bns", "act-owner");
        let peer = DID::new("bns", "act-peer");
        grant(&center, &peer, &owner, "act").await;

        let mut s1 = chat_at(&peer, vec![owner.clone()], "s1", 3_000_000);
        s1.to_session = Some("s1".to_string());
        let mut s2 = chat_at(&peer, vec![owner.clone()], "s2", 3_000_100);
        s2.to_session = Some("s2".to_string());
        inbound(&center, s1, "act", "act-1").await;
        inbound(&center, s2, "act", "act-2").await;

        let order = |page: &buckyos_api::SessionSummaryPage| {
            page.items
                .iter()
                .map(|i| i.session_id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            order(
                &list(
                    &center,
                    &owner,
                    SessionListLifecycleFilter::Active,
                    SessionListOrder::Activity,
                    None,
                    None
                )
                .await
            ),
            vec!["s2", "s1"]
        );

        // Reading s1 bumps updated_at_ms (legacy order) but not activity.
        let record_id = center
            .handle_list_session(
                owner.clone(),
                "s1".to_string(),
                None,
                None,
                None,
                None,
                None,
                ctx(),
            )
            .await
            .unwrap()
            .items[0]
            .record_id
            .clone();
        center
            .handle_update_record_state(record_id, RecipientState::Read, ctx())
            .await
            .unwrap();
        assert_eq!(
            order(
                &list(
                    &center,
                    &owner,
                    SessionListLifecycleFilter::Active,
                    SessionListOrder::Updated,
                    None,
                    None
                )
                .await
            ),
            vec!["s1", "s2"]
        );
        assert_eq!(
            order(
                &list(
                    &center,
                    &owner,
                    SessionListLifecycleFilter::Active,
                    SessionListOrder::Activity,
                    None,
                    None
                )
                .await
            ),
            vec!["s2", "s1"]
        );

        // An event (action log) in s1 does not move it either.
        let mut event = chat_at(&peer, vec![owner.clone()], "log", 3_000_200);
        event.kind = MsgObjKind::Event;
        event.to_session = Some("s1".to_string());
        inbound(&center, event, "act", "act-3").await;
        let page = list(
            &center,
            &owner,
            SessionListLifecycleFilter::Active,
            SessionListOrder::Activity,
            None,
            None,
        )
        .await;
        assert_eq!(order(&page), vec!["s2", "s1"]);
        assert_eq!(page.items[1].last_activity_ms, 3_000_000);
        assert_eq!(
            page.items[1].unread_count, 1,
            "persistent event still counts as unread"
        );

        // A new chat in s1 moves it first; paging with limit 1 is stable.
        let mut chat = chat_at(&peer, vec![owner.clone()], "s1 again", 3_000_300);
        chat.to_session = Some("s1".to_string());
        inbound(&center, chat, "act", "act-4").await;
        let first = list(
            &center,
            &owner,
            SessionListLifecycleFilter::Active,
            SessionListOrder::Activity,
            Some(1),
            None,
        )
        .await;
        assert_eq!(order(&first), vec!["s1"]);
        assert_eq!(first.next_cursor_updated_at_ms, Some(3_000_300));
        assert_eq!(first.next_cursor_session_id.as_deref(), Some("s1"));
        let second = list(
            &center,
            &owner,
            SessionListLifecycleFilter::Active,
            SessionListOrder::Activity,
            Some(1),
            Some((3_000_300, "s1".to_string())),
        )
        .await;
        assert_eq!(order(&second), vec!["s2"]);
        assert!(second.next_cursor_session_id.is_none());
    }

    #[tokio::test]
    async fn create_session_registers_empty_session_and_first_message_joins_it() {
        let (center, _tmp) = new_center("create").await;
        let hub = DID::new("bns", "hub-create");
        center.set_message_hub_did(hub);
        let owner = DID::new("bns", "cr-owner");
        let agent = DID::new("bns", "cr-agent");
        center.register_local_recipients([agent.clone()]);

        let create = |title: &str| MsgCenterCreateSessionReq {
            owner: owner.clone(),
            peer_did: agent.clone(),
            session_id: None,
            title: Some(title.to_string()),
            binding: Some(json!({ "kind": "native", "targetDid": agent.to_string() })),
            origin: None,
            set_default: false,
            memory_mode: SessionMemoryMode::Normal,
        };
        let first = center
            .handle_create_session(create("Plan"), ctx())
            .await
            .unwrap();
        let second = center
            .handle_create_session(create("Plan"), ctx())
            .await
            .unwrap();
        assert_ne!(
            first.session_id, second.session_id,
            "same title, independent sessions"
        );
        assert!(first.registered);
        assert_eq!(first.title.as_deref(), Some("Plan"));
        assert_eq!(first.origin.as_deref(), Some("manual"));

        let page = list(
            &center,
            &owner,
            SessionListLifecycleFilter::Active,
            SessionListOrder::Activity,
            None,
            None,
        )
        .await;
        assert_eq!(page.items.len(), 2);
        let empty = page
            .items
            .iter()
            .find(|i| i.session_id == first.session_id)
            .unwrap();
        assert!(empty.last_record.is_none());
        assert_eq!(empty.unread_count, 0);
        assert_eq!(empty.last_activity_ms, first.created_at_ms);
        assert_eq!(timeline_len(&center, &owner, &first.session_id).await, 0);

        // Caller-chosen id is idempotent; a title over 64 chars is rejected.
        let mut fixed = create("Fixed");
        fixed.session_id = Some("fixed-id".to_string());
        let a = center
            .handle_create_session(fixed.clone(), ctx())
            .await
            .unwrap();
        let b = center.handle_create_session(fixed, ctx()).await.unwrap();
        assert_eq!(a, b);
        assert!(center
            .handle_create_session(create(&"x".repeat(65)), ctx())
            .await
            .is_err());

        // The first message targets the session via to_session and lands there.
        let mut msg = chat_at(&owner, vec![agent.clone()], "hello", 4_000_000);
        msg.to_session = Some(first.session_id.clone());
        let sent_at = MessageCenter::now_ms();
        let post = center.handle_post_send(msg, None, ctx()).await.unwrap();
        assert!(post.ok, "{:?}", post.reason);
        assert_eq!(timeline_len(&center, &owner, &first.session_id).await, 1);
        let page = list(
            &center,
            &owner,
            SessionListLifecycleFilter::Active,
            SessionListOrder::Activity,
            None,
            None,
        )
        .await;
        let joined = page
            .items
            .iter()
            .find(|i| i.session_id == first.session_id)
            .unwrap();
        // What one sends sorts at its arrival, not at the device's stamp.
        assert!(joined.last_activity_ms >= sent_at, "{}", joined.last_activity_ms);
        assert_eq!(
            joined.last_record.as_ref().unwrap().record.box_kind,
            MailboxKind::Sent
        );
        assert!(joined.state.as_ref().unwrap().registered);

        // Deleting a registered session drops the registration too.
        center
            .handle_delete_session(owner.clone(), first.session_id.clone(), ctx())
            .await
            .unwrap();
        let page = list(
            &center,
            &owner,
            SessionListLifecycleFilter::All,
            SessionListOrder::Activity,
            None,
            None,
        )
        .await;
        assert!(page.items.iter().all(|i| i.session_id != first.session_id));
    }

    #[tokio::test]
    async fn owner_scoped_ui_state_is_isolated_and_cleared_by_delete() {
        let (center, _tmp) = new_center("ui-state").await;
        let a = DID::new("bns", "ui-a");
        let b = DID::new("bns", "ui-b");
        let peer = DID::new("bns", "ui-peer");
        grant(&center, &peer, &a, "ui").await;
        inbound(
            &center,
            chat_at(&peer, vec![a.clone()], "hi", 5_000_000),
            "ui",
            "ui-1",
        )
        .await;
        let session_id = format!("dm:{}", peer.to_string());

        center
            .handle_update_owner_ui_session_state(
                a.clone(),
                session_id.clone(),
                "ui.title".into(),
                json!("Mine"),
                ctx(),
            )
            .await
            .unwrap();
        let mine = center
            .handle_get_owner_ui_session_state(
                a.clone(),
                session_id.clone(),
                "ui.title".into(),
                ctx(),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(mine.value, json!("Mine"));
        assert!(center
            .handle_get_owner_ui_session_state(
                b.clone(),
                session_id.clone(),
                "ui.title".into(),
                ctx()
            )
            .await
            .unwrap()
            .is_none());
        assert!(
            center
                .handle_get_ui_session_state(session_id.clone(), "ui.title".into(), ctx())
                .await
                .unwrap()
                .is_none(),
            "legacy session-only KV is untouched"
        );
        assert_eq!(
            center
                .handle_list_owner_ui_session_state(a.clone(), session_id.clone(), ctx())
                .await
                .unwrap()
                .len(),
            1
        );
        center
            .handle_delete_session(a.clone(), session_id.clone(), ctx())
            .await
            .unwrap();
        assert!(center
            .handle_list_owner_ui_session_state(a.clone(), session_id.clone(), ctx())
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn a_session_keeps_the_memory_mode_it_was_created_with() {
        let (center, _tmp) = new_center("memory-mode").await;
        let owner = DID::new("bns", "alice");
        let agent = DID::new("web", "jarvis.test.buckyos.io");
        let created = center
            .handle_create_session(
                MsgCenterCreateSessionReq {
                    owner: owner.clone(),
                    peer_did: agent.clone(),
                    session_id: None,
                    title: None,
                    binding: None,
                    origin: None,
                    set_default: false,
                    memory_mode: SessionMemoryMode::NoReadWrite,
                },
                ctx(),
            )
            .await
            .unwrap();
        assert_eq!(created.memory_mode, SessionMemoryMode::NoReadWrite);
        let sid = created.session_id.clone();
        center.handle_archive_session(owner.clone(), sid.clone(), ctx()).await.unwrap();
        center.handle_restore_session(owner.clone(), sid.clone(), ctx()).await.unwrap();
        let state = center
            .handle_get_session_state(owner.clone(), sid.clone(), ctx())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(state.memory_mode, SessionMemoryMode::NoReadWrite);
        let listed = center
            .handle_list_sessions(owner.clone(), None, None, None, None, None, None, ctx())
            .await
            .unwrap();
        assert_eq!(
            listed.items[0].state.as_ref().unwrap().memory_mode,
            SessionMemoryMode::NoReadWrite
        );
    }

    #[tokio::test]
    async fn clear_session_hides_history_and_keeps_the_session() {
        let (center, _tmp) = new_center("clear").await;
        let owner = DID::new("bns", "clear-owner");
        let peer = DID::new("bns", "clear-peer");
        grant(&center, &peer, &owner, "clear").await;

        // A registered session: cleared, it stays listed with its title and UI state.
        let created = center
            .handle_create_session(
                MsgCenterCreateSessionReq {
                    owner: owner.clone(),
                    peer_did: peer.clone(),
                    session_id: None,
                    title: Some("Plans".to_string()),
                    binding: None,
                    origin: None,
                    set_default: false,
                    memory_mode: SessionMemoryMode::Normal,
                },
                ctx(),
            )
            .await
            .unwrap();
        let named = created.session_id.clone();
        for (text, at, key) in [("one", 6_000_000, "clear-1"), ("two", 6_001_000, "clear-2")] {
            let mut msg = chat_at(&peer, vec![owner.clone()], text, at);
            msg.to_session = Some(named.clone());
            inbound(&center, msg, "clear", key).await;
        }
        center
            .handle_update_owner_ui_session_state(
                owner.clone(),
                named.clone(),
                "ui.muted".into(),
                json!(true),
                ctx(),
            )
            .await
            .unwrap();
        assert_eq!(timeline_len(&center, &owner, &named).await, 2);

        let cleared = center
            .handle_clear_session(owner.clone(), named.clone(), ctx())
            .await
            .unwrap();
        assert!(cleared.registered);
        assert_eq!(cleared.title.as_deref(), Some("Plans"));
        assert_eq!(cleared.delete_watermark_sort_key, Some(6_001_000));
        assert!(cleared.deleted_at_ms.is_none());
        assert_eq!(timeline_len(&center, &owner, &named).await, 0);
        let page = list(
            &center,
            &owner,
            SessionListLifecycleFilter::Active,
            SessionListOrder::Activity,
            None,
            None,
        )
        .await;
        let summary = page
            .items
            .iter()
            .find(|item| item.session_id == named)
            .unwrap();
        assert_eq!(summary.unread_count, 0);
        assert!(summary.last_record.is_none());
        assert_eq!(
            center
                .handle_list_owner_ui_session_state(owner.clone(), named.clone(), ctx())
                .await
                .unwrap()
                .len(),
            1
        );

        // A replay of a cleared message stays hidden; the next message shows
        // even when its sender's clock is behind this node's.
        let mut replay = chat_at(&peer, vec![owner.clone()], "one", 6_000_000);
        replay.to_session = Some(named.clone());
        inbound(&center, replay, "clear", "clear-replay").await;
        assert_eq!(timeline_len(&center, &owner, &named).await, 0);
        let mut next = chat_at(&peer, vec![owner.clone()], "three", 6_002_000);
        next.to_session = Some(named.clone());
        inbound(&center, next, "clear", "clear-3").await;
        assert_eq!(timeline_len(&center, &owner, &named).await, 1);

        // Clearing again moves the watermark forward only.
        let again = center
            .handle_clear_session(owner.clone(), named.clone(), ctx())
            .await
            .unwrap();
        assert_eq!(again.delete_watermark_sort_key, Some(6_002_000));
        assert_eq!(timeline_len(&center, &owner, &named).await, 0);

        // A session known only from its records leaves the list until its next message.
        let direct = format!("dm:{}", peer.to_string());
        inbound(
            &center,
            chat_at(&peer, vec![owner.clone()], "hi", 6_003_000),
            "clear",
            "clear-dm-1",
        )
        .await;
        let cleared = center
            .handle_clear_session(owner.clone(), direct.clone(), ctx())
            .await
            .unwrap();
        assert!(!cleared.registered);
        let listed = |page: &buckyos_api::SessionSummaryPage| {
            page.items.iter().any(|item| item.session_id == direct)
        };
        assert!(!listed(
            &list(
                &center,
                &owner,
                SessionListLifecycleFilter::All,
                SessionListOrder::Activity,
                None,
                None
            )
            .await
        ));
        inbound(
            &center,
            chat_at(&peer, vec![owner.clone()], "back", 6_004_000),
            "clear",
            "clear-dm-2",
        )
        .await;
        assert!(listed(
            &list(
                &center,
                &owner,
                SessionListLifecycleFilter::All,
                SessionListOrder::Activity,
                None,
                None
            )
            .await
        ));
        assert_eq!(timeline_len(&center, &owner, &direct).await, 1);

        // An unknown session is not created by a clear.
        assert!(center
            .handle_clear_session(owner.clone(), "missing".to_string(), ctx())
            .await
            .is_err());
    }

    // ---- authorization -------------------------------------------------

    const TEST_PRIVATE_KEY: &str = r#"-----BEGIN PRIVATE KEY-----
MC4CAQAwBQYDK2VwBCIEIJBRONAzbwpIOwm0ugIQNyZJrDXxZF7HoPWAZesMedOr
-----END PRIVATE KEY-----"#;
    const TEST_PUBLIC_X: &str = "T4Quc1L6Ogu4N2tTKOvneV1yYnBcmhP89B_RsuFsJZ8";

    struct StaticKeyVerifier {
        key: DecodingKey,
        users: HashMap<String, DID>,
        /// agent → owner
        agents: HashMap<DID, DID>,
    }

    #[async_trait::async_trait]
    impl SessionTokenVerifier for StaticKeyVerifier {
        async fn authorize(
            &self,
            _token: &str,
            _resource: &str,
            _action: &str,
        ) -> std::result::Result<(), RPCErrors> {
            Ok(())
        }

        async fn verify(&self, token: &str) -> std::result::Result<RPCSessionToken, RPCErrors> {
            let mut parsed = RPCSessionToken::from_string(token)?;
            parsed.verify_by_key(&self.key)?;
            Ok(parsed)
        }

        async fn resolve_user_did(&self, user_id: &str) -> std::result::Result<DID, RPCErrors> {
            self.users
                .get(user_id)
                .cloned()
                .ok_or_else(|| RPCErrors::KeyNotExist(format!("users/{}/profile", user_id)))
        }

        async fn zone_agent(
            &self,
            did: &DID,
        ) -> std::result::Result<Option<ZoneAgentInfo>, RPCErrors> {
            Ok(self.agents.get(did).map(|owner| ZoneAgentInfo {
                owner: owner.clone(),
                allow_group: false,
            }))
        }
    }

    struct ScopedVerifier {
        inner: StaticKeyVerifier,
        resource: String,
        write: bool,
    }

    #[async_trait::async_trait]
    impl SessionTokenVerifier for ScopedVerifier {
        async fn verify(&self, token: &str) -> std::result::Result<RPCSessionToken, RPCErrors> {
            self.inner.verify(token).await
        }
        async fn resolve_user_did(&self, user: &str) -> std::result::Result<DID, RPCErrors> {
            self.inner.resolve_user_did(user).await
        }
        async fn zone_agent(
            &self,
            did: &DID,
        ) -> std::result::Result<Option<ZoneAgentInfo>, RPCErrors> {
            self.inner.zone_agent(did).await
        }
        async fn authorize(
            &self,
            _token: &str,
            resource: &str,
            action: &str,
        ) -> std::result::Result<(), RPCErrors> {
            if resource == self.resource && (action == "read" || self.write) {
                Ok(())
            } else {
                Err(RPCErrors::NoPermission("outside granted mailbox".into()))
            }
        }
    }

    #[tokio::test]
    async fn session_mailbox_grant_cannot_read_consume_or_move_other_sessions() {
        let (center, _tmp) = new_center("scoped-mailbox").await;
        let owner = DID::new("bns", "alice");
        let peer = DID::new("bns", "peer");
        let a = buckyos_api::MailboxAddress::new(owner.clone(), Some("a".into())).unwrap();
        let b = buckyos_api::MailboxAddress::new(owner.clone(), Some("b".into())).unwrap();
        let default = buckyos_api::MailboxAddress::new(owner.clone(), None).unwrap();
        grant(&center, &peer, &owner, "scoped").await;
        for session in ["a", "b", "default-source"] {
            let mut msg = make_msg(peer.clone(), vec![owner.clone()], MsgObjKind::Chat);
            msg.to_session = Some(session.into());
            inbound(&center, msg, "scoped", session).await;
        }
        let seed =
            buckyos_api::MailboxAddress::new(owner.clone(), Some("default-source".into())).unwrap();
        let seed_record = center
            .handle_get_next(seed, MailboxKind::Inbox, None, Some(false), None, ctx())
            .await
            .unwrap()
            .unwrap()
            .record;
        center
            .handle_move_record(seed_record.record_id.clone(), default.clone(), ctx())
            .await
            .unwrap();
        let other = center
            .handle_get_next(
                b.clone(),
                MailboxKind::Inbox,
                None,
                Some(false),
                None,
                ctx(),
            )
            .await
            .unwrap()
            .unwrap()
            .record;
        center
            .handle_archive_session(owner.clone(), "a".into(), ctx())
            .await
            .unwrap();
        let pending = center
            .handle_list_mailboxes(owner.clone(), MailboxKind::Inbox, ctx())
            .await
            .unwrap();
        assert_eq!(pending.len(), 3);
        for mailbox in [&default, &a, &b] {
            assert!(pending.contains(mailbox));
        }
        center.set_token_verifier(Arc::new(ScopedVerifier {
            inner: StaticKeyVerifier {
                key: DecodingKey::from_ed_components(TEST_PUBLIC_X).unwrap(),
                users: HashMap::from([("alice".into(), owner.clone())]),
                agents: HashMap::new(),
            },
            resource: a.resource(MailboxKind::Inbox),
            write: true,
        }));
        let mine = center
            .handle_peek_box(
                a.clone(),
                MailboxKind::Inbox,
                None,
                None,
                None,
                user_ctx("alice"),
            )
            .await
            .unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].record.mailbox, a);
        for mailbox in [b.clone(), default.clone()] {
            assert!(is_denied(
                center
                    .handle_get_next(
                        mailbox.clone(),
                        MailboxKind::Inbox,
                        None,
                        None,
                        None,
                        user_ctx("alice")
                    )
                    .await
            ));
            assert!(is_denied(
                center
                    .handle_peek_box(
                        mailbox.clone(),
                        MailboxKind::Inbox,
                        None,
                        None,
                        None,
                        user_ctx("alice")
                    )
                    .await
            ));
            assert!(is_denied(
                center
                    .handle_list_box_by_time(
                        mailbox,
                        MailboxKind::Inbox,
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        user_ctx("alice")
                    )
                    .await
            ));
        }
        for record in [&other, &seed_record] {
            assert!(is_denied(
                center
                    .handle_get_record(record.record_id.clone(), Some(true), user_ctx("alice"))
                    .await
            ));
            assert!(is_denied(
                center
                    .handle_get_message(record.msg_id.clone(), user_ctx("alice"))
                    .await
            ));
            assert!(is_denied(
                center
                    .handle_update_record_state(
                        record.record_id.clone(),
                        RecipientState::Read,
                        user_ctx("alice")
                    )
                    .await
            ));
            assert!(is_denied(
                center
                    .handle_update_record_session(
                        record.record_id.clone(),
                        "a".into(),
                        user_ctx("alice")
                    )
                    .await
            ));
            assert!(is_denied(
                center
                    .handle_move_record(record.record_id.clone(), a.clone(), user_ctx("alice"))
                    .await
            ));
        }
        let mine_id = mine[0].record.record_id.clone();
        assert!(is_denied(
            center
                .handle_move_record(mine_id.clone(), b.clone(), user_ctx("alice"))
                .await
        ));
        assert!(is_denied(
            center
                .handle_update_record_session(mine_id.clone(), "b".into(), user_ctx("alice"))
                .await
        ));
        assert!(is_denied(
            center
                .handle_list_mailboxes(owner.clone(), MailboxKind::Inbox, user_ctx("alice"))
                .await
        ));
        assert!(is_denied(
            center
                .handle_list_sessions(
                    owner.clone(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    user_ctx("alice")
                )
                .await
        ));
        assert!(is_denied(
            center
                .handle_get_next_delivery(owner.clone(), None, Some(true), user_ctx("alice"))
                .await
        ));
        assert!(is_denied(
            center
                .handle_get_next(
                    a.clone(),
                    MailboxKind::Inbox,
                    None,
                    None,
                    None,
                    RPCContext {
                        from_ip: Some("127.0.0.1".parse().unwrap()),
                        ..Default::default()
                    }
                )
                .await
        ));
        let taken = center
            .handle_get_next(
                a.clone(),
                MailboxKind::Inbox,
                None,
                None,
                None,
                user_ctx("alice"),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(taken.record.record_id, mine_id);
        assert_eq!(taken.record.state, RecipientState::Reading);
        assert!(center
            .handle_get_next(
                a.clone(),
                MailboxKind::Inbox,
                None,
                None,
                None,
                user_ctx("alice")
            )
            .await
            .unwrap()
            .is_none());
        center
            .handle_update_record_state(mine_id, RecipientState::Read, user_ctx("alice"))
            .await
            .unwrap();
        assert_eq!(
            center
                .handle_get_record(other.record_id, None, ctx())
                .await
                .unwrap()
                .unwrap()
                .record
                .state,
            RecipientState::Unread
        );
        assert_eq!(
            center
                .handle_get_next(default, MailboxKind::Inbox, None, None, None, ctx())
                .await
                .unwrap()
                .unwrap()
                .record
                .record_id,
            seed_record.record_id
        );
        center.set_token_verifier(Arc::new(ScopedVerifier {
            inner: StaticKeyVerifier {
                key: DecodingKey::from_ed_components(TEST_PUBLIC_X).unwrap(),
                users: HashMap::from([("alice".into(), owner)]),
                agents: HashMap::new(),
            },
            resource: b.resource(MailboxKind::Inbox),
            write: false,
        }));
        assert!(center
            .handle_get_next(
                b.clone(),
                MailboxKind::Inbox,
                None,
                Some(false),
                None,
                user_ctx("alice")
            )
            .await
            .unwrap()
            .is_some());
        assert!(is_denied(
            center
                .handle_get_next(
                    b,
                    MailboxKind::Inbox,
                    None,
                    Some(true),
                    None,
                    user_ctx("alice")
                )
                .await
        ));
    }

    #[tokio::test]
    async fn delegated_agent_session_is_consumable_through_the_rpc_boundary() {
        use kRPC::{RPCHandler, RPCRequest, RPCResult};
        let (center, _tmp) = new_center("delegated-agent").await;
        let user = DID::new("bns", "alice");
        let agent = DID::new("web", "agent.zone.example");
        center.register_local_recipients([agent.clone()]);
        let address =
            buckyos_api::MailboxAddress::new(agent.clone(), Some("approval/1".into())).unwrap();
        grant(&center, &user, &agent, "delegate").await;
        let mut msg = make_msg(user.clone(), vec![agent.clone()], MsgObjKind::Chat);
        msg.to_session = Some("approval/1".into());
        inbound(&center, msg, "delegate", "delegate").await;
        let install_grant = |write| {
            center.set_token_verifier(Arc::new(ScopedVerifier {
                inner: StaticKeyVerifier {
                    key: DecodingKey::from_ed_components(TEST_PUBLIC_X).unwrap(),
                    users: HashMap::from([("alice".into(), user.clone())]),
                    agents: HashMap::from([(agent.clone(), user.clone())]),
                },
                resource: address.resource(MailboxKind::Inbox),
                write,
            }))
        };
        let server = buckyos_api::MsgCenterServerHandler::new(center.clone());
        let request = || {
            let mut req = RPCRequest::new(
                "msg.get_next",
                json!({"mailbox": address.to_string(), "box_kind": "INBOX", "lock_on_take": true}),
            );
            req.token = user_ctx("alice").token;
            req
        };
        let ip = "127.0.0.1".parse().unwrap();
        install_grant(false);
        assert!(is_denied(server.handle_rpc_call(request(), ip).await));
        install_grant(true);
        let response = server.handle_rpc_call(request(), ip).await.unwrap();
        match response.result {
            RPCResult::Success(value) => {
                assert_eq!(
                    value["record"]["mailbox"],
                    json!("did:web:agent.zone.example/approval%2F1")
                );
                assert_eq!(value["record"]["session_id"], json!("approval/1"));
                assert_eq!(value["record"]["state"], json!("READING"));
            }
            other => panic!("unexpected response: {other:?}"),
        }
        let mut anonymous = request();
        anonymous.token = None;
        assert!(is_denied(server.handle_rpc_call(anonymous, ip).await));
    }

    fn signed_token(user_id: &str, principal_kind: TokenPrincipalKind) -> String {
        signed_for(
            user_id,
            principal_kind,
            AuthTarget::system(SystemServiceId::parse("control-panel").unwrap()),
        )
    }

    fn signed_for(user_id: &str, principal_kind: TokenPrincipalKind, target: AuthTarget) -> String {
        let now = buckyos_kit::buckyos_get_unix_timestamp();
        let mut token = RPCSessionToken {
            token_type: RPCSessionTokenType::JWT,
            token: None,
            aud: None,
            exp: Some(now + 3600),
            iss: Some(VERIFY_HUB_UNIQUE_ID.to_string()),
            jti: None,
            sub: Some(user_id.to_string()),
            appid: None,
            sudo: false,
            extra: HashMap::new(),
        };
        bind_token_principal_kind(&mut token, principal_kind);
        bind_token_target(&mut token, &target, TokenUse::Session).unwrap();
        token
            .generate_jwt(
                None,
                &EncodingKey::from_ed_pem(TEST_PRIVATE_KEY.as_bytes()).unwrap(),
            )
            .unwrap()
    }

    fn user_ctx(user_id: &str) -> RPCContext {
        RPCContext {
            token: Some(signed_token(user_id, TokenPrincipalKind::User)),
            ..Default::default()
        }
    }

    fn is_denied<T: std::fmt::Debug>(result: std::result::Result<T, RPCErrors>) -> bool {
        matches!(result, Err(RPCErrors::NoPermission(_)))
    }

    #[tokio::test]
    async fn app_conversation_rpc_limits_receipts_to_the_owner_and_source() {
        use kRPC::{RPCHandler, RPCRequest, RPCResult};
        let (center, _tmp) = new_center("embed-auth").await;
        let owner = DID::new("bns", "alice");
        let peer = DID::new("web", "agent.zone.example");
        center.set_token_verifier(Arc::new(StaticKeyVerifier {
            key: DecodingKey::from_ed_components(TEST_PUBLIC_X).unwrap(),
            users: HashMap::from([
                ("alice".into(), owner.clone()),
                ("bob".into(), DID::new("bns", "bob")),
            ]),
            agents: HashMap::from([(peer.clone(), owner.clone())]),
        }));
        center.set_message_hub_did(DID::new("bns", "hub"));
        center.register_local_recipients([peer.clone()]);
        let server = buckyos_api::MsgCenterServerHandler::new(center.clone());
        let ip = "127.0.0.1".parse().unwrap();
        let call = |method: &str, params, user: &str| {
            let mut req = RPCRequest::new(method, params);
            req.token = user_ctx(user).token;
            server.handle_rpc_call(req, ip)
        };
        let params = json!({"owner":owner, "peer_did":peer, "app_id":"notes", "conversation_key":"A"});
        assert!(is_denied(call("msg.open_app_session", params.clone(), "bob").await));
        let RPCResult::Success(opened) = call("msg.open_app_session", params, "alice").await.unwrap().result else { panic!() };
        assert_eq!(opened["created"], true);
        let id = &opened["session"]["session_id"];
        let mut request = json!({"owner":owner, "app_id":"notes", "session_id":id, "request_id":"1"});
        let mut send = request.clone();
        send["text"] = json!("private note");
        assert!(is_denied(call("msg.send_app_request", send.clone(), "bob").await));
        let RPCResult::Success(receipt) = call("msg.send_app_request", send, "alice").await.unwrap().result else { panic!() };
        assert_eq!(receipt["status"], "accepted");
        assert!(receipt["message_id"].is_string());
        assert_eq!(receipt.as_object().unwrap().len(), 3);
        assert!(is_denied(call("msg.get_app_request", request.clone(), "bob").await));
        let RPCResult::Success(again) = call("msg.get_app_request", request.clone(), "alice").await.unwrap().result else { panic!() };
        assert_eq!(again, receipt);
        for target in [
            AuthTarget::app("notes.buckyos.ai@alice".parse().unwrap()),
            AuthTarget::system(SystemServiceId::parse("repo-service").unwrap()),
        ] {
            let mut req = RPCRequest::new("msg.get_app_request", request.clone());
            req.token = Some(signed_for("alice", TokenPrincipalKind::User, target));
            assert!(is_denied(server.handle_rpc_call(req, ip).await));
        }
        request["app_id"] = json!("other");
        let RPCResult::Success(error) = call("msg.get_app_request", request, "alice").await.unwrap().result else { panic!() };
        assert_eq!(error, json!({"error":"denied", "retryable":false}));
    }

    #[tokio::test]
    async fn web_did_user_can_read_existing_requests_mark_read_and_reply_as_self() {
        let (center, _tmp) = new_center("web-user-auth").await;
        let devtest = DID::new("bns", "devtest");
        let lucy = DID::new("web", "lucy.test.buckyos.io");
        let wrong_lucy = DID::new("bns", "lucy");
        let group = DID::new("web", "team.test.buckyos.io");
        center.set_token_verifier(Arc::new(StaticKeyVerifier {
            key: DecodingKey::from_ed_components(TEST_PUBLIC_X).unwrap(),
            users: HashMap::from([
                ("devtest".into(), devtest.clone()),
                ("lucy".into(), lucy.clone()),
            ]),
            agents: HashMap::new(),
        }));
        center.register_local_recipients([devtest.clone(), lucy.clone(), group.clone()]);
        center.set_message_hub_did(DID::new("web", "msg-hub.test.buckyos.io"));
        let mut message = chat_at(&devtest, vec![lucy.clone()], "Hello Lucy", 7_000_000);
        message.to_session = Some("lucy-session".into());
        let message_id = message.gen_obj_id().0;
        inbound(&center, message, "lucy-session", "hello-lucy").await;

        let page = center
            .handle_list_sessions(
                lucy.clone(),
                None,
                None,
                None,
                None,
                None,
                None,
                user_ctx("lucy"),
            )
            .await
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].request_count, 1);
        let session_id = page.items[0].session_id.clone();
        let timeline = center
            .handle_list_session(
                lucy.clone(),
                session_id.clone(),
                None,
                None,
                None,
                None,
                Some(false),
                user_ctx("lucy"),
            )
            .await
            .unwrap();
        assert_eq!(timeline.items.len(), 1);
        assert_eq!(timeline.items[0].msg_id, message_id);
        assert_eq!(timeline.items[0].from, devtest);
        let record_id = timeline.items[0].record_id.clone();
        assert!(is_denied(
            center
                .handle_update_record_state(
                    record_id.clone(),
                    RecipientState::Read,
                    user_ctx("devtest")
                )
                .await
        ));
        let record = center
            .handle_update_record_state(record_id, RecipientState::Read, user_ctx("lucy"))
            .await
            .unwrap();
        assert_eq!(record.state, RecipientState::Read);
        assert_eq!(record.owner, lucy);

        assert!(is_denied(
            center
                .handle_list_sessions(
                    lucy.clone(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    user_ctx("devtest")
                )
                .await
        ));
        assert!(is_denied(
            center
                .handle_list_sessions(
                    wrong_lucy.clone(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    user_ctx("lucy")
                )
                .await
        ));
        assert!(is_denied(
            center
                .handle_list_sessions(group, None, None, None, None, None, None, user_ctx("lucy"))
                .await
        ));
        assert!(is_denied(
            center
                .handle_list_sessions(
                    lucy.clone(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    user_ctx("missing-profile")
                )
                .await
        ));

        let mut reply = chat_at(&lucy, vec![devtest.clone()], "Hello devtest", 7_000_100);
        reply.to_session = Some(session_id.clone());
        assert!(
            center
                .handle_post_send(reply.clone(), None, user_ctx("lucy"))
                .await
                .unwrap()
                .ok
        );
        reply.from = wrong_lucy;
        assert!(is_denied(
            center.handle_post_send(reply, None, user_ctx("lucy")).await
        ));
        let timeline = center
            .handle_list_session(
                lucy.clone(),
                session_id,
                None,
                None,
                None,
                None,
                Some(false),
                user_ctx("lucy"),
            )
            .await
            .unwrap();
        assert_eq!(timeline.items.len(), 2);
        assert!(timeline
            .items
            .iter()
            .any(|item| item.direction == SessionMessageDirection::Out && item.from == lucy));
    }

    #[tokio::test]
    async fn zone_user_sync_delivers_to_user_inbox_and_preserves_blocks() {
        let (center, _tmp) = new_center("zone-user-sync").await;
        let devtest = DID::new("bns", "devtest");
        let lucy = DID::new("web", "lucy.test.buckyos.io");
        let directory = crate::test_zone_directory(
            &[
                (&devtest, buckyos_api::UserType::Admin, &[]),
                (&lucy, buckyos_api::UserType::User, &[]),
            ],
            Default::default(),
        );
        crate::apply_zone_directory(&center, &directory)
            .await
            .unwrap();
        inbound(
            &center,
            chat_at(&devtest, vec![lucy.clone()], "New message", 8_000_000),
            "sync",
            "sync-1",
        )
        .await;
        let inbox = center
            .handle_peek_box(
                buckyos_api::MailboxAddress::new(
                    lucy.clone(),
                    Some(format!("dm:{}", devtest.to_string())),
                )
                .unwrap(),
                MailboxKind::Inbox,
                None,
                None,
                None,
                ctx(),
            )
            .await
            .unwrap();
        assert_eq!(inbox.len(), 1);
        let contact = center
            .handle_get_contact(lucy.clone(), Some(devtest.clone()), ctx())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(contact.access_level, buckyos_api::AccessGroupLevel::Allow);

        center
            .handle_block_contact(devtest.clone(), None, Some(lucy.clone()), ctx())
            .await
            .unwrap();
        crate::apply_zone_directory(&center, &directory)
            .await
            .unwrap();
        let result = center
            .handle_dispatch(
                chat_at(&devtest, vec![lucy.clone()], "Blocked message", 8_000_100),
                None,
                None,
                ctx(),
            )
            .await
            .unwrap();
        assert_eq!(result.dropped_recipients, vec![lucy.clone()]);
        let inbox = center
            .handle_peek_box(
                buckyos_api::MailboxAddress::new(lucy, Some(format!("dm:{}", devtest.to_string())))
                    .unwrap(),
                MailboxKind::Inbox,
                None,
                None,
                None,
                ctx(),
            )
            .await
            .unwrap();
        assert_eq!(inbox.len(), 1);
    }

    fn zone_agent_of(owner: &DID, profile: serde_json::Value) -> crate::zone_agent::ZoneAgent {
        let did = DID::new("web", "xiaobai.test.buckyos.io");
        crate::zone_agent::ZoneAgent {
            agent_id: buckyos_api::AgentId::from_agent_did(&did).unwrap(),
            doc: crate::zone_agent::test_support::agent_document(&did, owner),
            settings: Default::default(),
            profile: serde_json::from_value(profile).unwrap(),
        }
    }

    #[tokio::test]
    async fn zone_agent_sync_establishes_mutual_friendship_without_a_tunnel() {
        let (center, _tmp) = new_center("zone-agent-sync").await;
        let owner = DID::new("web", "alice.test.buckyos.io");
        let agent = zone_agent_of(&owner, json!({"display_name": "Xiaobai"}));
        let users = vec![crate::contact_mgr::ZoneUserContactSeed {
            avatar: None,
            did: owner.clone(),
            name: "Alice".into(),
            note: None,
            bindings: vec![],
            tags: vec![],
        }];
        crate::sync_zone_agent_contacts(&center, &users, &[agent.clone()])
            .await
            .unwrap();
        let agent_did = agent.did().clone();

        for (sender, recipient, name, tag) in [
            (&owner, &agent_did, "Alice", "zone_user"),
            (&agent_did, &owner, "Xiaobai", "zone_agent"),
        ] {
            let contact = center
                .handle_get_contact(sender.clone(), Some(recipient.clone()), ctx())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(contact.access_level, buckyos_api::AccessGroupLevel::Allow);
            assert_eq!(contact.name, name);
            assert!(contact.tags.iter().any(|value| value == tag));
            inbound(
                &center,
                chat_at(sender, vec![recipient.clone()], "Hello", 8_100_000),
                "agent-sync",
                &sender.to_string(),
            )
            .await;
            let mailbox = buckyos_api::MailboxAddress::new(
                recipient.clone(),
                Some(format!("dm:{}", sender.to_string())),
            )
            .unwrap();
            for (kind, count) in [(MailboxKind::Inbox, 1), (MailboxKind::RequestBox, 0)] {
                let records = center
                    .handle_peek_box(mailbox.clone(), kind, None, None, None, ctx())
                    .await
                    .unwrap();
                assert_eq!(records.len(), count);
            }
        }
        assert!(center
            .handle_get_contact(agent_did.clone(), Some(DID::new("bns", "bob")), ctx())
            .await
            .unwrap()
            .is_none());

        center
            .handle_block_contact(agent_did.clone(), None, Some(owner.clone()), ctx())
            .await
            .unwrap();
        center
            .handle_update_contact(
                owner.clone(),
                buckyos_api::ContactPatch {
                    access_level: Some(buckyos_api::AccessGroupLevel::Stranger),
                    ..Default::default()
                },
                Some(agent_did.clone()),
                ctx(),
            )
            .await
            .unwrap();
        crate::sync_zone_agent_contacts(&center, &users, &[agent.clone()])
            .await
            .unwrap();
        for (sender, recipient, level) in [
            (&owner, &agent_did, buckyos_api::AccessGroupLevel::Stranger),
            (&agent_did, &owner, buckyos_api::AccessGroupLevel::Block),
        ] {
            let contact = center
                .handle_get_contact(sender.clone(), Some(recipient.clone()), ctx())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(contact.access_level, level);
        }
    }

    #[tokio::test]
    async fn zone_agent_sync_preserves_an_existing_block_on_first_sync() {
        let (center, _tmp) = new_center("zone-agent-block").await;
        let owner = DID::new("bns", "alice");
        let agent = zone_agent_of(&owner, json!({}));
        let agent_did = agent.did().clone();
        for (sender, recipient) in [(&agent_did, &owner), (&owner, &agent_did)] {
            center
                .handle_block_contact(sender.clone(), None, Some(recipient.clone()), ctx())
                .await
                .unwrap();
        }
        crate::sync_zone_agent_contacts(&center, &[], &[agent.clone()])
            .await
            .unwrap();
        for (sender, recipient) in [(&agent_did, &owner), (&owner, &agent_did)] {
            let result = center
                .handle_dispatch(
                    chat_at(sender, vec![recipient.clone()], "Blocked", 8_200_000),
                    None,
                    None,
                    ctx(),
                )
                .await
                .unwrap();
            assert_eq!(result.dropped_recipients, vec![recipient.clone()]);
        }
    }

    #[tokio::test]
    async fn zone_user_tokens_scope_reads_and_writes_to_the_owner() {
        let (center, _tmp) = new_center("auth").await;
        let alice = DID::new("bns", "alice");
        let bob = DID::new("bns", "bob");
        let agent = DID::new("web", "xiaobai.zone.example");
        center.set_token_verifier(Arc::new(StaticKeyVerifier {
            key: DecodingKey::from_ed_components(TEST_PUBLIC_X).unwrap(),
            users: HashMap::from([("alice".into(), alice.clone()), ("bob".into(), bob.clone())]),
            agents: HashMap::from([(agent.clone(), alice.clone())]),
        }));
        center.register_local_recipients([alice.clone(), bob.clone(), agent.clone()]);
        let peer = DID::new("bns", "auth-peer");
        for owner in [&alice, &bob, &agent] {
            grant(&center, &peer, owner, "auth").await;
        }
        inbound(
            &center,
            chat_at(
                &peer,
                vec![alice.clone(), bob.clone(), agent.clone()],
                "hi",
                6_000_000,
            ),
            "auth",
            "auth-1",
        )
        .await;
        let session_id = format!("dm:{}", peer.to_string());

        let list_as = |owner: DID, ctx: RPCContext| {
            let center = center.clone();
            async move {
                center
                    .handle_list_sessions(owner, None, None, None, None, None, None, ctx)
                    .await
            }
        };
        // Self and one's own zone-hosted agent are readable; another user
        // and another user's agent are not.
        assert_eq!(
            list_as(alice.clone(), user_ctx("alice"))
                .await
                .unwrap()
                .items
                .len(),
            1
        );
        assert_eq!(
            list_as(agent.clone(), user_ctx("alice"))
                .await
                .unwrap()
                .items
                .len(),
            1
        );
        assert!(is_denied(list_as(bob.clone(), user_ctx("alice")).await));
        assert!(is_denied(list_as(agent.clone(), user_ctx("bob")).await));
        assert!(is_denied(
            center
                .handle_list_session(
                    bob.clone(),
                    session_id.clone(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    user_ctx("alice")
                )
                .await
        ));
        // Observation is read-only: no writes as the agent or as another user.
        assert!(is_denied(
            center
                .handle_archive_session(agent.clone(), session_id.clone(), user_ctx("alice"))
                .await
        ));
        assert!(is_denied(
            center
                .handle_update_owner_ui_session_state(
                    agent.clone(),
                    session_id.clone(),
                    "ui.title".into(),
                    json!("x"),
                    user_ctx("alice")
                )
                .await
        ));
        let bob_record = center
            .handle_list_session(
                bob.clone(),
                session_id.clone(),
                None,
                None,
                None,
                None,
                None,
                user_ctx("bob"),
            )
            .await
            .unwrap()
            .items[0]
            .record_id
            .clone();
        assert!(is_denied(
            center
                .handle_update_record_state(
                    bob_record.clone(),
                    RecipientState::Read,
                    user_ctx("alice")
                )
                .await
        ));
        assert!(center
            .handle_update_record_state(bob_record, RecipientState::Read, user_ctx("bob"))
            .await
            .is_ok());
        assert!(is_denied(
            center
                .handle_post_send(
                    chat_at(&bob, vec![peer.clone()], "as bob", 6_000_100),
                    None,
                    user_ctx("alice")
                )
                .await
        ));
        // Own writes succeed; a forged token is rejected; no token keeps the
        // legacy in-process behaviour.
        assert!(center
            .handle_archive_session(alice.clone(), session_id.clone(), user_ctx("alice"))
            .await
            .is_ok());
        let forged = RPCContext {
            token: Some("eyJhbGciOiJFZERTQSJ9.e30.invalid".to_string()),
            ..Default::default()
        };
        assert!(is_denied(list_as(alice.clone(), forged).await));
        assert_eq!(list_as(bob.clone(), ctx()).await.unwrap().items.len(), 1);
        // System principals keep their service-level access.
        let system = RPCContext {
            token: Some(signed_token("msg-center", TokenPrincipalKind::System)),
            ..Default::default()
        };
        assert_eq!(list_as(bob.clone(), system).await.unwrap().items.len(), 1);
    }

    #[tokio::test]
    async fn ingress_principal_decides_the_inbox_only_for_in_process_tunnels() {
        let (center, _tmp) = new_center("ingress-principal").await;
        let alice = DID::new("bns", "alice");
        let bob = DID::new("bns", "bob");
        let agent = DID::new("web", "xiaobai.zone.example");
        center.set_token_verifier(Arc::new(StaticKeyVerifier {
            key: DecodingKey::from_ed_components(TEST_PUBLIC_X).unwrap(),
            users: HashMap::from([("alice".into(), alice.clone()), ("bob".into(), bob.clone())]),
            agents: HashMap::from([(agent.clone(), alice.clone())]),
        }));
        center.register_local_recipients([alice.clone(), bob.clone(), agent.clone()]);
        center
            .upsert_zone_user_contacts(
                vec![crate::contact_mgr::ZoneUserContactSeed {
                    avatar: None,
                    did: alice.clone(),
                    name: "Alice".into(),
                    note: None,
                    bindings: vec![],
                    tags: vec![],
                }],
                Some(agent.clone()),
            )
            .await
            .unwrap();
        let for_alice = || IngressContext {
            platform: Some("telegram".into()),
            extra: Some(json!({"chat_type": "user", "principal_did": alice.to_string()})),
            ..Default::default()
        };
        let owner_endpoint = DID::new("msgtunnel", "10001.user.tg-main");
        let stranger_endpoint = DID::new("msgtunnel", "20002.user.tg-main");
        for (sender, ingress, key, caller) in [
            (&owner_endpoint, for_alice(), "owner", ctx()),
            (
                &stranger_endpoint,
                IngressContext {
                    platform: Some("telegram".into()),
                    ..Default::default()
                },
                "stranger",
                ctx(),
            ),
            (&bob, for_alice(), "forged", user_ctx("bob")),
        ] {
            center
                .handle_dispatch(
                    chat_at(sender, vec![agent.clone()], key, 9_000_000),
                    Some(ingress),
                    Some(key.into()),
                    caller,
                )
                .await
                .unwrap();
        }

        let peek = |sender: &DID, kind: MailboxKind| {
            let center = center.clone();
            let mailbox = buckyos_api::MailboxAddress::new(
                agent.clone(),
                Some(format!("dm:{}", sender.to_string())),
            )
            .unwrap();
            async move {
                center
                    .handle_peek_box(mailbox, kind, None, None, None, ctx())
                    .await
                    .unwrap()
            }
        };
        let owner_inbox = peek(&owner_endpoint, MailboxKind::Inbox).await;
        assert_eq!(owner_inbox.len(), 1);
        assert_eq!(owner_inbox[0].record.from, owner_endpoint);
        assert_eq!(
            owner_inbox[0]
                .record
                .ingress
                .as_ref()
                .unwrap()
                .extra
                .as_ref()
                .unwrap()["principal_did"],
            json!(alice.to_string())
        );
        for sender in [&stranger_endpoint, &bob] {
            assert!(peek(sender, MailboxKind::Inbox).await.is_empty());
            let requests = peek(sender, MailboxKind::RequestBox).await;
            assert_eq!(requests.len(), 1);
            let principal = requests[0]
                .record
                .ingress
                .as_ref()
                .and_then(|ingress| ingress.extra.as_ref())
                .and_then(|extra| extra.get("principal_did"));
            assert!(principal.is_none());
        }
    }

    #[tokio::test]
    async fn contact_admission_is_owner_scoped_and_creates_missing_contacts() {
        let (center, _tmp) = new_center("contact-auth").await;
        let alice = DID::new("bns", "alice");
        let bob = DID::new("bns", "bob");
        center.set_token_verifier(Arc::new(StaticKeyVerifier {
            key: DecodingKey::from_ed_components(TEST_PUBLIC_X).unwrap(),
            users: HashMap::from([("alice".into(), alice.clone()), ("bob".into(), bob.clone())]),
            agents: HashMap::new(),
        }));
        center.register_local_recipients([alice.clone(), bob.clone()]);
        let sender = DID::new("web", "carol.zone.example");
        let accept = buckyos_api::ContactPatch {
            access_level: Some(buckyos_api::AccessGroupLevel::Allow),
            ..Default::default()
        };

        // A sender that only reached the request box has no contact record;
        // accepting it creates one and later messages are admitted.
        let before = center
            .handle_check_access_permission(
                sender.clone(),
                None,
                Some(alice.clone()),
                user_ctx("alice"),
            )
            .await
            .unwrap();
        assert!(!before.allow_delivery || before.level != buckyos_api::AccessGroupLevel::Allow);
        let contact = center
            .handle_update_contact(
                sender.clone(),
                accept.clone(),
                Some(alice.clone()),
                user_ctx("alice"),
            )
            .await
            .unwrap();
        assert_eq!(contact.access_level, buckyos_api::AccessGroupLevel::Allow);
        let after = center
            .handle_check_access_permission(
                sender.clone(),
                None,
                Some(alice.clone()),
                user_ctx("alice"),
            )
            .await
            .unwrap();
        assert_eq!(after.level, buckyos_api::AccessGroupLevel::Allow);
        assert!(after.allow_delivery);

        // Other edits still need an existing contact.
        let rename = buckyos_api::ContactPatch {
            name: Some("Dave".into()),
            ..Default::default()
        };
        assert!(center
            .handle_update_contact(
                DID::new("web", "dave.zone.example"),
                rename,
                Some(alice.clone()),
                user_ctx("alice")
            )
            .await
            .is_err());

        // A user changes only their own store; the system scope is service only.
        assert!(is_denied(
            center
                .handle_update_contact(
                    sender.clone(),
                    accept.clone(),
                    Some(bob.clone()),
                    user_ctx("alice")
                )
                .await
        ));
        assert!(is_denied(
            center
                .handle_block_contact(sender.clone(), None, Some(bob.clone()), user_ctx("alice"))
                .await
        ));
        assert!(is_denied(
            center
                .handle_update_contact(sender.clone(), accept.clone(), None, user_ctx("alice"))
                .await
        ));
        assert!(is_denied(
            center
                .handle_list_contacts(Default::default(), Some(bob.clone()), user_ctx("alice"))
                .await
        ));
        assert!(center
            .handle_list_contacts(Default::default(), None, user_ctx("alice"))
            .await
            .is_ok());
        assert!(center
            .handle_update_contact(sender, accept, Some(bob.clone()), user_ctx("bob"))
            .await
            .is_ok());
    }
}

#[tokio::test]
async fn concurrent_consumers_take_each_record_once_and_moves_survive_restart() {
    let (center, tmp) = new_center("concurrent-mailbox").await;
    let owner = DID::new("bns", "consumer");
    let peer = DID::new("bns", "producer");
    let address = buckyos_api::MailboxAddress::new(owner.clone(), Some("work".into())).unwrap();
    center
        .handle_grant_temporary_access(
            vec![peer.clone()],
            "work".into(),
            60,
            Some(owner.clone()),
            ctx(),
        )
        .await
        .unwrap();
    let mut msg = make_msg(peer, vec![owner.clone()], MsgObjKind::Chat);
    msg.to_session = Some("work".into());
    center
        .handle_dispatch(
            msg.clone(),
            Some(IngressContext {
                context_id: Some("work".into()),
                ..Default::default()
            }),
            None,
            ctx(),
        )
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        center.handle_get_next(address.clone(), MailboxKind::Inbox, None, None, None, ctx()),
        center.handle_get_next(address.clone(), MailboxKind::Inbox, None, None, None, ctx()),
    );
    let records: Vec<_> = [a.unwrap(), b.unwrap()].into_iter().flatten().collect();
    assert_eq!(records.len(), 1);
    let record = &records[0].record;
    let default = buckyos_api::MailboxAddress::new(owner.clone(), None).unwrap();
    center
        .handle_move_record(record.record_id.clone(), default.clone(), ctx())
        .await
        .unwrap();
    center
        .handle_dispatch(
            msg,
            Some(IngressContext {
                context_id: Some("work".into()),
                ..Default::default()
            }),
            None,
            ctx(),
        )
        .await
        .unwrap();
    let conn = format!(
        "sqlite:///{}?mode=rwc",
        tmp.path().join("msg-center.db").display()
    );
    let reopened = open_center_at(&conn).await;
    assert!(reopened
        .handle_peek_box(address, MailboxKind::Inbox, None, None, None, ctx())
        .await
        .unwrap()
        .is_empty());
    let moved = reopened
        .handle_peek_box(default, MailboxKind::Inbox, None, None, None, ctx())
        .await
        .unwrap();
    assert_eq!(moved.len(), 1);
    assert!(moved[0].record.session_id.is_none());
    assert_eq!(moved[0].record.state, RecipientState::Reading);
}

#[tokio::test]
async fn post_send_idempotency_key_is_scoped_to_the_sender_session() {
    let (center, _tmp) = new_center("session-idempotency").await;
    center.set_message_hub_did(DID::new("bns", "hub"));
    let owner = DID::new("bns", "sender");
    let peer = DID::new("bns", "recipient");
    let mut results = Vec::new();
    for session in ["session-a", "session-b"] {
        let mut msg = make_msg(owner.clone(), vec![peer.clone()], MsgObjKind::Chat);
        msg.to_session = Some(session.into());
        let expected = msg.gen_obj_id().0;
        let first = center
            .handle_post_send(msg.clone(), Some("same-key".into()), ctx())
            .await
            .unwrap();
        let replay = center
            .handle_post_send(msg, Some("same-key".into()), ctx())
            .await
            .unwrap();
        assert!(first.ok);
        assert_eq!(first.msg_id, expected);
        assert_eq!(first.msg_id, replay.msg_id);
        results.push(first.msg_id);
    }
    assert_ne!(results[0], results[1]);
}

#[test]
fn malformed_record_owners_are_rejected_without_panicking() {
    for record_id in [
        "",
        "did",
        "did:",
        "did:bns:",
        "alice|INBOX|msg|v",
        "did:bns:alice/session|INBOX|msg|v",
    ] {
        assert!(MessageCenter::owner_from_record_id(record_id).is_err());
    }
}

fn edit_capable(text_only: bool) -> crate::msg_tunnel::EditCapability {
    crate::msg_tunnel::EditCapability {
        supported: true,
        edit_window_ms: None,
        text_only,
    }
}

#[tokio::test]
async fn edit_capability_follows_the_post_send_route_of_every_target() {
    let (center, _tmp) = new_center("edit_capability").await;
    let hub = DID::new("bns", "hub");
    center.set_message_hub_did(hub.clone());
    center.declare_edit_capability(&hub, edit_capable(false));
    let tg = DID::new("bns", "tg-tunnel");
    center
        .register_tunnel("tg-main".to_string(), tg.clone(), "telegram".to_string())
        .unwrap();
    let mail = DID::new("bns", "mail-tunnel");
    center
        .register_tunnel("mail-main".to_string(), mail.clone(), "email".to_string())
        .unwrap();
    center.declare_edit_capability(&mail, Default::default());

    let author = DID::new("bns", "agent");
    let native = DID::new("bns", "bob");
    let tg_user = DID::new("msgtunnel", "12345.user.tg-main");
    let mail_user = DID::new("msgtunnel", "42.user.mail-main");
    let capability = |to: Vec<DID>| {
        let center = center.clone();
        let msg = make_msg(author.clone(), to, MsgObjKind::Chat);
        async move { center.handle_get_edit_capability(msg, ctx()).await.unwrap() }
    };

    let native_chat = capability(vec![native.clone()]).await;
    assert!(native_chat.editable);
    assert_eq!(native_chat.reason, None);
    assert!(!native_chat.text_only);

    // A registered tunnel that declared nothing is unknown, not editable.
    let undeclared = capability(vec![tg_user.clone()]).await;
    assert!(!undeclared.editable);
    assert_eq!(undeclared.reason.as_deref(), Some("unknown"));

    center.declare_edit_capability(&tg, edit_capable(true));
    let telegram = capability(vec![tg_user.clone()]).await;
    assert!(telegram.editable);
    assert!(telegram.text_only);

    let email = capability(vec![mail_user.clone()]).await;
    assert!(!email.editable);
    assert_eq!(email.reason.as_deref(), Some("tunnel:email unsupported"));

    // Several targets: editable only if all of them are.
    let mixed_ok = capability(vec![native.clone(), tg_user.clone()]).await;
    assert!(mixed_ok.editable);
    assert!(mixed_ok.text_only);
    let mixed = capability(vec![native.clone(), mail_user]).await;
    assert!(!mixed.editable);
    assert_eq!(mixed.reason.as_deref(), Some("tunnel:email unsupported"));

    let unroutable = capability(vec![DID::new("msgtunnel", "1.user.no-such-tunnel")]).await;
    assert!(!unroutable.editable);
    assert!(unroutable.reason.unwrap().contains("no-such-tunnel"));

    // The query neither sends nor persists anything.
    for transport in [hub, tg, mail] {
        assert!(center
            .handle_get_next_delivery(transport, Some(true), None, ctx())
            .await
            .unwrap()
            .is_none());
    }
    assert!(center
        .handle_list_mailboxes(author, MailboxKind::Sent, ctx())
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn reactions_and_their_redactions_arrive_read_and_never_count_as_unread() {
    use ndn_lib::{MsgRelType, MsgRelation, ObjId};

    let (center, _tmp) = new_center("reaction_unread").await;
    let author = DID::new("bns", "author");
    let alice = DID::new("bns", "alice");
    let relation = |rel: MsgRelType, target: &ObjId, key: Option<&str>| {
        let mut msg = make_msg(author.clone(), vec![alice.clone()], MsgObjKind::Chat);
        msg.relates_to = Some(MsgRelation { rel, target: target.clone(), key: key.map(str::to_string) });
        msg
    };
    let unread = || {
        let center = center.clone();
        let alice = alice.clone();
        async move {
            let sessions = center
                .handle_list_sessions(alice, None, None, None, None, None, None, ctx())
                .await
                .unwrap();
            assert_eq!(sessions.items.len(), 1);
            sessions.items[0].unread_count
        }
    };

    let original = make_msg(author.clone(), vec![alice.clone()], MsgObjKind::Chat);
    let original_id = original.gen_obj_id().0;
    center.handle_dispatch(original, None, None, ctx()).await.unwrap();
    assert_eq!(unread().await, 1);

    // A quick reaction is folded into its target by every client and has no
    // row of its own to be read with, so it must not raise the unread count.
    let reaction = relation(MsgRelType::Reaction, &original_id, Some("👍"));
    let reaction_id = reaction.gen_obj_id().0;
    center.handle_dispatch(reaction, None, None, ctx()).await.unwrap();
    assert_eq!(unread().await, 1);
    // Cancelling the reaction is a redaction of the reaction message.
    center
        .handle_dispatch(relation(MsgRelType::Redact, &reaction_id, None), None, None, ctx())
        .await
        .unwrap();
    assert_eq!(unread().await, 1);

    // An edit is still read with the bubble that shows it, so it counts.
    let mut edit = relation(MsgRelType::Edit, &original_id, None);
    edit.content.content = "edited".to_string();
    center.handle_dispatch(edit, None, None, ctx()).await.unwrap();
    assert_eq!(unread().await, 2);

    let session_id = format!("dm:{}", author.to_string());
    let timeline = center
        .handle_list_session(alice.clone(), session_id, None, None, None, Some(false), None, ctx())
        .await
        .unwrap();
    let state_of = |id: &ObjId| timeline.items.iter().find(|item| item.msg_id == *id).unwrap().recipient_state.clone();
    assert_eq!(state_of(&original_id), Some(RecipientState::Unread));
    assert_eq!(state_of(&reaction_id), Some(RecipientState::Read));
}

#[tokio::test]
async fn private_edit_is_validated_on_the_receiving_side() {
    use ndn_lib::{MsgRelType, MsgRelation, ObjId};

    let (center, _tmp) = new_center("private_edit").await;
    let author = DID::new("bns", "author");
    let other = DID::new("bns", "mallory");
    let alice = DID::new("bns", "alice");
    let relation = |from: &DID, rel: MsgRelType, target: &ObjId, text: &str| {
        let mut msg = make_msg(from.clone(), vec![alice.clone()], MsgObjKind::Chat);
        msg.relates_to = Some(MsgRelation::new(rel, target.clone()));
        msg.content.content = text.to_string();
        msg
    };
    let dispatch = |msg: MsgObject| {
        let center = center.clone();
        async move { center.handle_dispatch(msg, None, None, ctx()).await }
    };
    let rejected = |result: Result<buckyos_api::DispatchResult, kRPC::RPCErrors>, reason: &str| {
        let error = result.unwrap_err().to_string();
        assert!(error.contains(reason), "{error} should contain {reason}");
    };

    let original = make_msg(author.clone(), vec![alice.clone()], MsgObjKind::Chat);
    let original_id = original.gen_obj_id().0;
    let foreign = make_msg(other.clone(), vec![alice.clone()], MsgObjKind::Chat);
    let foreign_id = foreign.gen_obj_id().0;
    for msg in [original.clone(), foreign] {
        assert_eq!(dispatch(msg).await.unwrap().delivered_recipients.len(), 1);
    }

    let edit = relation(&author, MsgRelType::Edit, &original_id, "edited");
    let edit_id = edit.gen_obj_id().0;
    let accepted = dispatch(edit).await.unwrap();
    assert_eq!(accepted.delivered_recipients, vec![alice.clone()]);

    // Someone else's message, in the same recipient's inbox.
    rejected(
        dispatch(relation(&author, MsgRelType::Edit, &foreign_id, "hijack")).await,
        "edit-not-allowed",
    );
    // The target is itself a relation message.
    rejected(
        dispatch(relation(
            &author,
            MsgRelType::Edit,
            &edit_id,
            "edit of edit",
        ))
        .await,
        "edit-not-allowed",
    );
    // The recipient never received the target.
    let unseen = make_msg(author.clone(), vec![alice.clone()], MsgObjKind::Chat);
    rejected(
        dispatch(relation(
            &author,
            MsgRelType::Edit,
            &unseen.gen_obj_id().0,
            "unseen",
        ))
        .await,
        "not-found",
    );
    // The original lives in another conversation.
    let mut elsewhere = relation(&author, MsgRelType::Edit, &original_id, "elsewhere");
    elsewhere.to_session = Some("other-session".to_string());
    rejected(dispatch(elsewhere).await, "not-found");

    // Once the author redacted the original it can no longer be edited.
    dispatch(relation(&author, MsgRelType::Redact, &original_id, ""))
        .await
        .unwrap();
    rejected(
        dispatch(relation(
            &author,
            MsgRelType::Edit,
            &original_id,
            "too late",
        ))
        .await,
        "not-found",
    );
}

/// #874: the user's device clock may run ahead of or behind the Zone; a
/// question still sorts before the Agent's placeholder, its edit and a
/// direct answer, and after the answer it follows.
mod sender_clock {
    use super::*;
    use ndn_lib::{MsgRelType, MsgRelation, ObjId};
    use std::time::Duration;

    const SKEW_MS: i64 = 10_000;

    struct Chat {
        center: MessageCenter,
        _tmp: TempDir,
        owner: DID,
        agent: DID,
    }

    impl Chat {
        async fn new(tag: &str) -> Self {
            let (center, tmp) = new_center(tag).await;
            center.set_message_hub_did(DID::new("bns", "hub"));
            let owner = DID::new("bns", "player");
            let agent = DID::new("bns", "jarvis");
            center
                .handle_grant_temporary_access(
                    vec![agent.clone()],
                    "clock".to_string(),
                    3600,
                    Some(owner.clone()),
                    ctx(),
                )
                .await
                .unwrap();
            Self {
                center,
                _tmp: tmp,
                owner,
                agent,
            }
        }

        /// The user's device posts a question stamped by its own clock.
        async fn ask(&self, skew_ms: i64) -> ObjId {
            let mut msg = make_msg(
                self.owner.clone(),
                vec![self.agent.clone()],
                MsgObjKind::Chat,
            );
            msg.created_at_ms = MessageCenter::now_ms().saturating_add_signed(skew_ms);
            let id = msg.gen_obj_id().0;
            assert!(
                self.center
                    .handle_post_send(msg, None, ctx())
                    .await
                    .unwrap()
                    .ok
            );
            settle().await;
            id
        }

        /// The Agent answers on the Zone's clock: a new message, or an edit
        /// of its placeholder.
        async fn answer(&self, edits: Option<&ObjId>) -> ObjId {
            let mut msg = make_msg(
                self.agent.clone(),
                vec![self.owner.clone()],
                MsgObjKind::Chat,
            );
            msg.created_at_ms = MessageCenter::now_ms();
            msg.relates_to = edits.map(|target| MsgRelation {
                rel: MsgRelType::Edit,
                target: target.clone(),
                key: None,
            });
            let id = msg.gen_obj_id().0;
            let ingress = IngressContext {
                context_id: Some("clock".to_string()),
                ..Default::default()
            };
            let dispatched = self
                .center
                .handle_dispatch(msg, Some(ingress), None, ctx())
                .await
                .unwrap();
            assert!(dispatched.ok);
            settle().await;
            id
        }

        async fn timeline(&self) -> Vec<ObjId> {
            self.center
                .handle_list_session(
                    self.owner.clone(),
                    format!("dm:{}", self.agent.to_string()),
                    None,
                    None,
                    None,
                    Some(false),
                    Some(false),
                    ctx(),
                )
                .await
                .unwrap()
                .items
                .into_iter()
                .map(|item| item.msg_id)
                .collect()
        }
    }

    /// Records a few milliseconds apart, so no two share a sort key.
    async fn settle() {
        tokio::time::sleep(Duration::from_millis(3)).await;
    }

    #[tokio::test]
    async fn questions_sort_before_their_answers_whatever_the_device_clock() {
        for skew in [SKEW_MS, -SKEW_MS] {
            let chat = Chat::new("clock").await;
            let mut expected = Vec::new();
            // Two questions answered through a placeholder and its edit.
            for _ in 0..2 {
                let question = chat.ask(skew).await;
                let placeholder = chat.answer(None).await;
                let edit = chat.answer(Some(&placeholder)).await;
                expected.extend([question, placeholder, edit]);
            }
            // A direct answer, then a question asked right after it.
            let question = chat.ask(skew).await;
            let answer = chat.answer(None).await;
            let next = chat.ask(skew).await;
            expected.extend([question, answer, next]);
            assert_eq!(chat.timeline().await, expected, "device clock {skew:+} ms");
        }
    }

    #[tokio::test]
    async fn stored_future_sort_keys_are_moved_back_to_arrival_on_open() {
        let (center, tmp) = new_center("clock_migrate").await;
        let owner = DID::new("bns", "player");
        let agent = DID::new("bns", "jarvis");
        center
            .handle_grant_temporary_access(
                vec![agent.clone()],
                "clock".into(),
                3600,
                Some(owner.clone()),
                ctx(),
            )
            .await
            .unwrap();
        for text in ["direct", "group"] {
            let mut msg = make_msg(agent.clone(), vec![owner.clone()], MsgObjKind::Chat);
            msg.content.content = text.to_string();
            let ingress = IngressContext {
                context_id: Some("clock".into()),
                ..Default::default()
            };
            center
                .handle_dispatch(msg, Some(ingress), None, ctx())
                .await
                .unwrap();
        }
        // What a record of an earlier version holds: a sort key from a
        // device clock ahead of this node. The second one stands for a
        // group record, ordered by its host and left as it is.
        let future = MessageCenter::now_ms() + 60_000;
        let pool = center.msg_box_db.pool();
        sqlx::query("UPDATE mailbox_records SET sort_key = ?")
            .bind(future as i64)
            .execute(pool)
            .await
            .unwrap();
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT record_id, created_at_ms FROM mailbox_records ORDER BY record_id",
        )
        .fetch_all(pool)
        .await
        .unwrap();
        assert_eq!(rows.len(), 2);
        let (group_record, _) = &rows[1];
        sqlx::query("UPDATE mailbox_records SET tags_json = ? WHERE record_id = ?")
            .bind(r#"["group:did:bns:team","session_seq:7"]"#)
            .bind(group_record)
            .execute(pool)
            .await
            .unwrap();
        drop(center);

        let center = open_center_at(&format!(
            "sqlite:///{}?mode=rwc",
            tmp.path()
                .join("msg-center.db")
                .to_string_lossy()
                .replace('\\', "/")
        ))
        .await;
        let stored: Vec<(String, i64)> =
            sqlx::query_as("SELECT record_id, sort_key FROM mailbox_records ORDER BY record_id")
                .fetch_all(center.msg_box_db.pool())
                .await
                .unwrap();
        assert_eq!(stored[0], (rows[0].0.clone(), rows[0].1));
        assert_eq!(stored[1], (group_record.clone(), future as i64));
    }
}

#[path = "test_app_conversation.rs"]
mod app_conversation;
