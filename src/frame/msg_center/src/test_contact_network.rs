use crate::message_hub::MessageHubExecutor;
use crate::msg_box_db::MsgBoxDbMgr;
use crate::msg_center::MessageCenter;
use crate::msg_tunnel::DeliveryExecutor;
use crate::network_directory::test_support::StaticDirectory;
use crate::test_cross_zone::{connect, documents, sign_as, zone_server, ZONE_A, ZONE_B};
use buckyos_api::{CustodyResolver, ResolveFailure, StaticCustodyResolver};
use crate::owner_session::{SessionTokenVerifier, ZoneAgentInfo};
use buckyos_api::{
    bind_token_principal_kind, bind_token_target, AccessGroupLevel, AuthTarget, Contact,
    ContactQuery, DeliveryRecord, DeliveryRecordWithObject, DeliveryState, FriendRequest, FriendRequestDirection,
    FriendRequestPage, FriendRequestResult, FriendState, LookupKind, LookupResult, MailboxAddress,
    MailboxKind, MsgCenterHandler, SystemServiceId, TokenPrincipalKind, TokenUse,
};
use jsonwebtoken::{DecodingKey, EncodingKey};
use kRPC::{RPCContext, RPCErrors, RPCSessionToken, RPCSessionTokenType};
use name_lib::DID;
use ndn_lib::{MsgContent, MsgObjKind, MsgObject};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use tempfile::{tempdir, TempDir};

const ZONE_A_KEY: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJBRONAzbwpIOwm0ugIQNyZJrDXxZF7HoPWAZesMedOr\n-----END PRIVATE KEY-----";
const ZONE_A_DEVICE: &str = "T4Quc1L6Ogu4N2tTKOvneV1yYnBcmhP89B_RsuFsJZ8";
const ZONE_B_KEY: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIF5zplRSY5MsYbBMdbzItH90daUlrx/OflPm8Kp9m2j1\n-----END PRIVATE KEY-----";

fn user(name: &str, zone: &str) -> DID {
    DID::new("web", &format!("{name}.{zone}"))
}

fn hub() -> DID {
    DID::new("web", "hub.local.example")
}

async fn open(tag: &str, zone: &str, users: &[DID]) -> (MessageCenter, TempDir) {
    let tmp = tempdir().unwrap();
    let path = format!(
        "sqlite://{}?mode=rwc",
        tmp.path().join(format!("{tag}.db")).display()
    );
    let db = MsgBoxDbMgr::open_default_sqlite(&path).await.unwrap();
    let center = MessageCenter::open_with_db(db).await.unwrap();
    center.cyfs_dispatch.write().unwrap().target_zone = Some(zone.into());
    center.register_local_recipients(users.iter().cloned());
    center.set_message_hub_did(hub());
    (center, tmp)
}

async fn rpc(c: &MessageCenter, method: &str, params: Value) -> Result<Value, RPCErrors> {
    c.contact_ext_rpc(method, params, RPCContext::default()).await
}

async fn send_request(c: &MessageCenter, owner: &DID, peer: &DID) -> FriendRequestResult {
    serde_json::from_value(
        rpc(
            c,
            "contact.send_friend_request",
            json!({"did":peer,"message":"hi","contact_mgr_owner":owner}),
        )
        .await
        .unwrap(),
    )
    .unwrap()
}

async fn respond(c: &MessageCenter, owner: &DID, request_id: &str, decision: &str) -> FriendRequestResult {
    serde_json::from_value(
        rpc(
            c,
            "contact.respond_friend_request",
            json!({"request_id":request_id,"decision":decision,"contact_mgr_owner":owner}),
        )
        .await
        .unwrap(),
    )
    .unwrap()
}

async fn requests(c: &MessageCenter, owner: &DID) -> Vec<FriendRequest> {
    let page: FriendRequestPage = serde_json::from_value(
        rpc(
            c,
            "contact.list_friend_requests",
            json!({"contact_mgr_owner":owner}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    page.items
}

async fn contact(c: &MessageCenter, owner: &DID, peer: &DID) -> Option<Contact> {
    c.contact_mgr
        .get_contact(peer.clone(), Some(owner.clone()))
        .await
        .unwrap()
}

async fn friend_state(c: &MessageCenter, owner: &DID, peer: &DID) -> FriendState {
    contact(c, owner, peer)
        .await
        .map(|c| c.friend_state)
        .unwrap_or_default()
}

async fn dm_records(c: &MessageCenter, owner: &DID, peer: &DID, kind: MailboxKind) -> usize {
    let mailbox = MailboxAddress::new(owner.clone(), Some(format!("dm:{}", peer.to_string()))).unwrap();
    c.msg_box_db
        .list_records(&mailbox, &kind, None, false)
        .await
        .unwrap()
        .len()
}

/// Run the native executor over one queued record; the record as reported.
async fn pump_once(c: &MessageCenter) -> Option<DeliveryRecord> {
    let record = c
        .msg_box_db
        .take_next_delivery(&hub(), u64::MAX / 2, true)
        .await
        .unwrap()?;
    let msg = c.load_message(&record.envelope.msg_id).await.unwrap();
    let id = record.delivery_id.clone();
    let report = MessageHubExecutor::new(hub(), c.clone())
        .execute_delivery(DeliveryRecordWithObject {
            record,
            msg: Some(msg),
        })
        .await
        .unwrap();
    c.handle_report_delivery(id.clone(), report, RPCContext::default())
        .await
        .unwrap();
    c.msg_box_db.get_delivery(&id).await.unwrap()
}

/// Run the native executor over everything queued, as the delivery pump does.
async fn pump(c: &MessageCenter) -> usize {
    let mut delivered = 0;
    while let Some(record) = pump_once(c).await {
        if record.state == DeliveryState::Sent {
            delivered += 1;
        }
    }
    delivered
}

/// Alice on Zone A and Bob on Zone B, each Zone signing with its OOD device
/// and reaching the other without configured routes: senders log in at the
/// other Zone's verify-hub by assertion.
struct TwoZones {
    a: MessageCenter,
    b: MessageCenter,
    alice: DID,
    bob: DID,
    device_a: DID,
    documents: Arc<StaticCustodyResolver>,
    _keep: (
        TempDir,
        TempDir,
        tokio::task::JoinHandle<()>,
        tokio::task::JoinHandle<()>,
    ),
}

/// Serve both centers, each as its Zone, and connect them to each other.
async fn link(
    a: &MessageCenter,
    b: &MessageCenter,
    documents: &Arc<StaticCustodyResolver>,
) -> (String, String, tokio::task::JoinHandle<()>, tokio::task::JoinHandle<()>) {
    sign_as(a, &ZONE_A, documents.clone());
    sign_as(b, &ZONE_B, documents.clone());
    let serve = |center: MessageCenter, request| async move {
        crate::cyfs_dispatch::serve(&center, request).await
    };
    let (url_a, sa) = zone_server(a.clone(), &ZONE_A, serve).await;
    let (url_b, sb) = zone_server(b.clone(), &ZONE_B, serve).await;
    connect(a, &ZONE_A, documents, HashMap::from([("b.example".to_string(), url_b.clone())]));
    connect(b, &ZONE_B, documents, HashMap::from([("a.example".to_string(), url_a.clone())]));
    (url_a, url_b, sa, sb)
}

async fn two_zones(tag: &str) -> TwoZones {
    let alice = user("alice", "a.example");
    let bob = user("bob", "b.example");
    let (a, ta) = open(&format!("{tag}-a"), "a.example", &[alice.clone()]).await;
    let (b, tb) = open(&format!("{tag}-b"), "b.example", &[bob.clone()]).await;
    let documents = Arc::new(documents(&[
        (&ZONE_A, vec![alice.clone()]),
        (&ZONE_B, vec![bob.clone()]),
    ]));
    let (_url_a, _url_b, sa, sb) = link(&a, &b, &documents).await;
    TwoZones {
        a,
        b,
        alice,
        bob,
        device_a: ZONE_A.device(),
        documents,
        _keep: (ta, tb, sa, sb),
    }
}

/// `inner`, except that the next `failures` lookups of `did` time out.
struct SlowResolver {
    inner: Arc<StaticCustodyResolver>,
    did: DID,
    failures: std::sync::Mutex<usize>,
}

impl SlowResolver {
    fn new(inner: Arc<StaticCustodyResolver>, did: DID, failures: usize) -> Arc<Self> {
        Arc::new(Self {
            inner,
            did,
            failures: std::sync::Mutex::new(failures),
        })
    }
}

#[async_trait::async_trait]
impl CustodyResolver for SlowResolver {
    async fn resolve(
        &self,
        did: &DID,
        doc_type: Option<name_lib::DidDocType>,
        revision: name_client::Revision,
    ) -> Result<name_lib::EncodedDocument, ResolveFailure> {
        if did == &self.did {
            let mut left = self.failures.lock().unwrap();
            if *left > 0 {
                *left -= 1;
                return Err(ResolveFailure::Timeout);
            }
        }
        self.inner.resolve(did, doc_type, revision).await
    }
}

#[tokio::test]
async fn friend_requests_flow_inside_one_zone() {
    let alice = user("alice", "z.example");
    let bob = user("bob", "z.example");
    let (c, _tmp) = open("one-zone", "z.example", &[alice.clone(), bob.clone()]).await;

    let sent = send_request(&c, &alice, &bob).await;
    assert_eq!(sent.friend_state, FriendState::OutgoingPending);
    let request = sent.request.unwrap();
    assert_eq!(
        request.delivery.as_ref().map(|d| d.state),
        Some(buckyos_api::FriendDeliveryState::Delivered)
    );
    assert_eq!(friend_state(&c, &bob, &alice).await, FriendState::IncomingPending);
    assert_eq!(dm_records(&c, &bob, &alice, MailboxKind::RequestBox).await, 1);
    assert_eq!(dm_records(&c, &alice, &bob, MailboxKind::Sent).await, 1);
    let incoming = requests(&c, &bob).await;
    assert_eq!(incoming.len(), 1);
    assert_eq!(incoming[0].request_id, request.request_id);
    assert_eq!(incoming[0].message.as_deref(), Some("hi"));

    // Replaying the same request message changes nothing.
    let msg = c
        .load_message(&ndn_lib::ObjId::new(request.msg_id.as_deref().unwrap()).unwrap())
        .await
        .unwrap();
    c.dispatch_to_receiver(msg, None, bob.clone(), "https://local/replay/inbox".into())
        .await
        .unwrap();
    assert_eq!(requests(&c, &bob).await.len(), 1);
    // Asking again while pending returns the same request.
    assert_eq!(
        send_request(&c, &alice, &bob).await.request.unwrap().request_id,
        request.request_id
    );

    let accepted = respond(&c, &bob, &request.request_id, "accept").await;
    assert_eq!(accepted.friend_state, FriendState::Friend);
    assert_eq!(friend_state(&c, &alice, &bob).await, FriendState::Friend);
    for (owner, peer) in [(&alice, &bob), (&bob, &alice)] {
        assert_eq!(
            contact(&c, owner, peer).await.unwrap().access_level,
            AccessGroupLevel::Allow
        );
    }
    assert_eq!(
        requests(&c, &alice).await[0].state,
        buckyos_api::FriendRequestState::Accepted
    );
    // Accept / control messages leave no mailbox record.
    assert_eq!(dm_records(&c, &alice, &bob, MailboxKind::Inbox).await, 0);

    let removed: FriendRequestResult = serde_json::from_value(
        rpc(
            &c,
            "contact.remove_friend",
            json!({"did":bob,"contact_mgr_owner":alice}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(removed.friend_state, FriendState::None);
    assert_eq!(friend_state(&c, &bob, &alice).await, FriendState::None);
    assert_eq!(
        contact(&c, &bob, &alice).await.unwrap().access_level,
        AccessGroupLevel::Stranger
    );
}

#[tokio::test]
async fn accepting_a_friend_keeps_the_first_image_and_text_in_one_direct_session() {
    use ndn_lib::{MsgContentFormat, RefItem, RefRole, RefTarget};

    let alice = user("alice", "z.example");
    let bob = user("bob", "z.example");
    let (c, _tmp) = open("first-dm", "z.example", &[alice.clone(), bob.clone()]).await;
    let create = buckyos_api::MsgCenterCreateSessionReq::from_json(json!({
        "owner": alice, "peer_did": bob, "session_id": format!("dm:{}", bob.to_string()),
        "binding": {"kind": "native", "targetDid": bob}, "origin": "manual"
    }))
    .unwrap();
    c.handle_create_session(create, RPCContext::default()).await.unwrap();

    let file = ndn_lib::build_named_object_by_json("file", &json!({"name":"photo.png"})).0;
    let image = MsgContent {
        format: Some(MsgContentFormat::ImagePng),
        refs: vec![RefItem {
            role: RefRole::Input,
            target: RefTarget::DataObj { obj_id: file, uri_hint: None },
            label: Some("photo.png".into()),
        }],
        ..Default::default()
    };
    let text = MsgContent { content: "33".into(), ..Default::default() };
    let mut ids = Vec::new();
    for (created_at_ms, content) in [(1, image), (2, text)] {
        let msg = MsgObject {
            from: alice.clone(),
            to: vec![bob.clone()],
            kind: MsgObjKind::Chat,
            created_at_ms,
            content,
            ..Default::default()
        };
        let post = c.handle_post_send(msg, None, RPCContext::default()).await.unwrap();
        assert!(post.ok, "{:?}", post.reason);
        ids.push(post.msg_id.to_string());
    }
    assert_eq!(pump(&c).await, 2);
    assert_eq!(dm_counts(&c, &bob, &alice).await, (2, 2));
    let request = send_request(&c, &alice, &bob).await.request.unwrap();
    ids.push(request.msg_id.unwrap());
    let (pending, unread) = dm_counts(&c, &bob, &alice).await;
    assert_eq!(pending, 3);
    respond(&c, &bob, &request.request_id, "accept").await;

    for (owner, peer, kind, expected_unread) in [
        (&alice, &bob, MailboxKind::Sent, 0),
        (&bob, &alice, MailboxKind::Inbox, unread),
    ] {
        let sessions = c
            .list_sessions_scoped(owner.clone(), None, None, None, None, None, None)
            .await
            .unwrap()
            .items;
        assert_eq!(sessions.len(), 1);
        let session = &sessions[0];
        assert_eq!(session.session_id, format!("dm:{}", peer.to_string()));
        assert_eq!((session.request_count, session.unread_count), (0, expected_unread));
        let page = c
            .list_session_scoped(owner.clone(), session.session_id.clone(), None, None, None, Some(false), None)
            .await
            .unwrap();
        assert!(page.items.iter().all(|item| item.box_kind == kind));
        assert_eq!(page.items.iter().map(|item| item.msg_id.to_string()).collect::<Vec<_>>(), ids);
    }
}

#[tokio::test]
async fn ignore_cancel_block_and_cooldown() {
    let zone = "z.example";
    let bob = user("bob", zone);
    let carol = user("carol", zone);
    let dave = user("dave", zone);
    let gina = user("gina", zone);
    let (c, _tmp) = open("rules", zone, &[bob.clone(), carol.clone(), dave.clone(), gina.clone()]).await;

    let first = send_request(&c, &carol, &bob).await.request.unwrap();
    let ignored = respond(&c, &bob, &first.request_id, "ignore").await;
    assert_eq!(ignored.friend_state, FriendState::None);
    assert_eq!(friend_state(&c, &bob, &carol).await, FriendState::None);
    // The sender is not told; a new request inside the cooldown is dropped.
    assert_eq!(friend_state(&c, &carol, &bob).await, FriendState::OutgoingPending);
    rpc(
        &c,
        "contact.cancel_friend_request",
        json!({"request_id":first.request_id,"contact_mgr_owner":carol}),
    )
    .await
    .unwrap();
    let again = send_request(&c, &carol, &bob).await.request.unwrap();
    assert_ne!(again.request_id, first.request_id);
    assert!(requests(&c, &bob)
        .await
        .iter()
        .all(|r| r.request_id != again.request_id));

    let pending = send_request(&c, &dave, &bob).await.request.unwrap();
    assert_eq!(friend_state(&c, &bob, &dave).await, FriendState::IncomingPending);
    rpc(
        &c,
        "contact.cancel_friend_request",
        json!({"request_id":pending.request_id,"contact_mgr_owner":dave}),
    )
    .await
    .unwrap();
    assert_eq!(friend_state(&c, &bob, &dave).await, FriendState::None);
    assert!(requests(&c, &bob)
        .await
        .iter()
        .any(|r| r.request_id == pending.request_id
            && r.state == buckyos_api::FriendRequestState::Cancelled));

    c.handle_block_contact(gina.clone(), None, Some(bob.clone()), RPCContext::default())
        .await
        .unwrap();
    let blocked = send_request(&c, &gina, &bob).await.request.unwrap();
    assert_eq!(
        blocked.delivery.map(|d| d.state),
        Some(buckyos_api::FriendDeliveryState::Failed)
    );
    assert!(requests(&c, &bob)
        .await
        .iter()
        .all(|r| r.peer_did != gina));
    assert_eq!(dm_records(&c, &bob, &gina, MailboxKind::RequestBox).await, 0);
    // The owner cannot ask someone they block.
    assert!(rpc(
        &c,
        "contact.send_friend_request",
        json!({"did":gina,"contact_mgr_owner":bob}),
    )
    .await
    .is_err());
}

#[tokio::test]
async fn zone_relations_are_friends_and_cannot_be_removed() {
    let zone = "z.example";
    let alice = user("alice", zone);
    let bob = user("bob", zone);
    let (c, _tmp) = open("system", zone, &[alice.clone(), bob.clone()]).await;
    c.upsert_zone_user_contacts(
        vec![crate::contact_mgr::ZoneUserContactSeed {
            did: bob.clone(),
            name: "Bob".into(),
            avatar: None,
            note: None,
            bindings: vec![],
            tags: vec![buckyos_api::CONTACT_TAG_ZONE_USER.into()],
        }],
        Some(alice.clone()),
    )
    .await
    .unwrap();
    assert_eq!(friend_state(&c, &alice, &bob).await, FriendState::Friend);
    let sent = send_request(&c, &alice, &bob).await;
    assert_eq!(sent.friend_state, FriendState::Friend);
    assert!(sent.request.is_none());
    for method in ["contact.remove_friend", "contact.remove_contact"] {
        let error = rpc(&c, method, json!({"did":bob,"contact_mgr_owner":alice}))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("system-relation"), "{method}: {error}");
    }
    let friends = c
        .contact_mgr
        .list_contacts(
            ContactQuery {
                friend_state: Some(FriendState::Friend),
                tag: Some(buckyos_api::CONTACT_TAG_ZONE_USER.into()),
                ..Default::default()
            },
            Some(alice.clone()),
        )
        .await
        .unwrap();
    assert_eq!(friends.len(), 1);
}

#[tokio::test]
async fn removing_a_contact_withdraws_requests_and_keeps_history() {
    let zone = "z.example";
    let alice = user("alice", zone);
    let bob = user("bob", zone);
    let (c, _tmp) = open("remove", zone, &[alice.clone(), bob.clone()]).await;
    send_request(&c, &alice, &bob).await;
    rpc(&c, "contact.remove_contact", json!({"did":bob,"contact_mgr_owner":alice}))
        .await
        .unwrap();
    assert!(contact(&c, &alice, &bob).await.is_none());
    assert_eq!(friend_state(&c, &bob, &alice).await, FriendState::None);
    assert_eq!(dm_records(&c, &alice, &bob, MailboxKind::Sent).await, 1);
    let unknown = rpc(&c, "contact.remove_contact", json!({"did":bob,"contact_mgr_owner":alice}))
        .await
        .unwrap_err();
    assert!(unknown.to_string().contains("not-found"));
}

async fn dm_counts(c: &MessageCenter, owner: &DID, peer: &DID) -> (u64, u64) {
    let session = format!("dm:{}", peer.to_string());
    c.msg_box_db
        .list_visible_session_index(owner)
        .await
        .unwrap()
        .into_iter()
        .find(|entry| entry.session_id == session)
        .map(|entry| (entry.request_count, entry.unread_count))
        .unwrap_or_default()
}

/// An accepted request leaves its message in the request box; deleting the
/// friend afterwards must not turn it into a new request (nor a new unread).
#[tokio::test]
async fn removing_a_former_requester_does_not_raise_a_request_again() {
    let zone = "z.example";
    let alice = user("alice", zone);
    let bob = user("bob", zone);
    let (c, _tmp) = open("remove-requester", zone, &[alice.clone(), bob.clone()]).await;
    let sent = send_request(&c, &bob, &alice).await;
    let request = requests(&c, &alice)
        .await
        .into_iter()
        .find(|r| r.direction == FriendRequestDirection::Incoming)
        .expect("alice got the request");
    assert_eq!(request.request_id, sent.request.unwrap().request_id);
    assert_eq!(dm_counts(&c, &alice, &bob).await.0, 1);
    respond(&c, &alice, &request.request_id, "accept").await;
    assert_eq!(friend_state(&c, &alice, &bob).await, FriendState::Friend);
    // Accepting answers the request: nothing is left open while they are friends.
    let (requests_now, unread_before) = dm_counts(&c, &alice, &bob).await;
    assert_eq!(requests_now, 0);
    rpc(&c, "contact.remove_contact", json!({"did":bob,"contact_mgr_owner":alice}))
        .await
        .unwrap();
    assert!(contact(&c, &alice, &bob).await.is_none());
    assert_eq!(dm_counts(&c, &alice, &bob).await, (0, unread_before));
    // The conversation and its history stay.
    assert_eq!(dm_records(&c, &alice, &bob, MailboxKind::Inbox).await, 1);
    assert_eq!(dm_records(&c, &alice, &bob, MailboxKind::RequestBox).await, 0);
}

#[tokio::test]
async fn lookup_merges_relations_zone_and_resolved_candidates() {
    let zone = "z.example";
    let alice = user("alice", zone);
    let bob = user("bob", zone);
    let remote = DID::new("bns", "nora");
    let (c, _tmp) = open("lookup", zone, &[alice.clone(), bob.clone()]).await;
    c.directory.set(StaticDirectory::with(vec![(
        remote.clone(),
        LookupKind::User,
        "Nora",
        "nora.example",
    )]));
    c.upsert_zone_user_contacts(
        vec![crate::contact_mgr::ZoneUserContactSeed {
            did: bob.clone(),
            name: "Bob Chen".into(),
            avatar: None,
            note: None,
            bindings: vec![],
            tags: vec![],
        }],
        Some(alice.clone()),
    )
    .await
    .unwrap();
    let lookup = |input: &str| {
        let c = c.clone();
        let alice = alice.clone();
        let input = input.to_string();
        async move {
            serde_json::from_value::<LookupResult>(
                rpc(&c, "contact.lookup", json!({"input":input,"contact_mgr_owner":alice}))
                    .await
                    .unwrap(),
            )
            .unwrap()
        }
    };
    let text = lookup("Bob Ch").await;
    assert_eq!(text.candidates.len(), 1);
    assert_eq!(text.candidates[0].did, bob);
    assert_eq!(text.candidates[0].section, buckyos_api::LookupSection::Zone);
    assert_eq!(text.candidates[0].relation.friend_state, FriendState::Friend);
    assert_eq!(
        text.candidates[0].reachability.state,
        buckyos_api::ReachabilityState::Local
    );

    // A bare name of someone already known does not go to the name service.
    let known = lookup("bob").await;
    assert_eq!(known.input_kind, buckyos_api::LookupInputKind::Name);
    assert_eq!(known.candidates.len(), 1);
    assert_eq!(known.candidates[0].did, bob);
    assert!(known.error.is_none());

    let resolved = lookup("nora").await;
    assert_eq!(resolved.input_kind, buckyos_api::LookupInputKind::Name);
    let nora = &resolved.candidates[0];
    assert_eq!(nora.did, remote);
    assert_eq!(nora.name.as_deref(), Some("Nora"));
    assert_eq!(nora.section, buckyos_api::LookupSection::Resolved);
    assert_eq!(nora.reachability.state, buckyos_api::ReachabilityState::Routable);
    assert_eq!(nora.reachability.zone.as_deref(), Some("nora.example"));
    assert!(!nora.relation.is_contact);

    let missing = lookup("did:bns:ghost").await;
    assert!(missing.candidates.is_empty());
    assert_eq!(missing.error.unwrap().code, "not-found");
    let bad = lookup("did:web:g.example?nothing=1").await;
    assert_eq!(bad.error.unwrap().code, "invalid-input");
}

#[tokio::test]
async fn exact_lookup_enriches_an_unnamed_contact_without_changing_the_address_book() {
    let zone = "z.example";
    let alice = user("alice", zone);
    let peer = DID::new("web", "demo.buckyos.io");
    let (c, _tmp) = open("lookup-unnamed-contact", zone, &[alice.clone()]).await;
    c.contact_mgr
        .mutate_contact(
            Some(&alice),
            &peer,
            Some(buckyos_api::ContactSource::AutoInferred),
            |_| {},
        )
        .await
        .unwrap();
    let directory = StaticDirectory::with(vec![(
        peer.clone(),
        LookupKind::User,
        "Demo User",
        "demo.buckyos.io",
    )]);
    let public_avatar = "https://demo.buckyos.io/person.png";
    directory
        .0
        .lock()
        .unwrap()
        .get_mut(&peer.to_string())
        .unwrap()
        .avatar = Some(public_avatar.into());
    c.directory.set(directory.clone());
    let lookup = || async {
        let result: LookupResult = serde_json::from_value(
            rpc(
                &c,
                "contact.lookup",
                json!({"input":peer.to_string(),"contact_mgr_owner":alice}),
            )
            .await
            .unwrap(),
        )
        .unwrap();
        assert!(result.error.is_none());
        let candidate = result.candidates.into_iter().next().unwrap();
        assert_eq!(candidate.did, peer);
        assert!(candidate.relation.is_contact);
        candidate
    };

    let enriched = lookup().await;
    assert_eq!(enriched.name.as_deref(), Some("Demo User"));
    assert_eq!(enriched.avatar.as_deref(), Some(public_avatar));
    assert_eq!(
        enriched.reachability.zone.as_deref(),
        Some("demo.buckyos.io")
    );
    let stored = contact(&c, &alice, &peer).await.unwrap();
    assert_eq!(stored.name, peer.to_string());
    assert!(stored.avatar.is_none());

    // One DID can publish both a Zone and an Owner. Only the latter names the person.
    c.directory.set(StaticDirectory::with(vec![(
        peer.clone(), LookupKind::Zone, "Demo Zone", "demo.buckyos.io",
    )]));
    let zone_only = lookup().await;
    assert!(zone_only.name.is_none());
    assert!(zone_only.avatar.is_none());
    c.directory.set(StaticDirectory::with(vec![]));
    assert!(lookup().await.name.is_none());

    c.directory.set(directory);
    c.contact_mgr
        .mutate_contact(Some(&alice), &peer, None, |contact| {
            contact.name = "Work contact".into();
            contact.avatar = Some("https://z.example/saved.png".into());
        })
        .await
        .unwrap();
    let saved = lookup().await;
    assert_eq!(saved.name.as_deref(), Some("Work contact"));
    assert_eq!(saved.avatar.as_deref(), Some("https://z.example/saved.png"));
}

#[tokio::test]
async fn lookup_finds_remote_user_from_zone_url_without_creating_contact() {
    let zone = "z.example";
    let alice = user("alice", zone);
    let remote = DID::new("bns", "lurenpluto");
    let (c, _tmp) = open("lookup-url", zone, &[alice.clone()]).await;
    c.directory.set(StaticDirectory::with(vec![(
        remote.clone(),
        LookupKind::User,
        "lurenpluto",
        "lurenpluto.web3.buckyos.ai",
    )]));
    for input in [
        "https://lurenpluto.web3.buckyos.ai",
        "https://lurenpluto.web3.buckyos.ai/",
        "lurenpluto.web3.buckyos.ai",
    ] {
        let result: LookupResult = serde_json::from_value(
            rpc(
                &c,
                "contact.lookup",
                json!({
                    "input":input,
                    "kinds":["user","agent","msgtunnel","unknown"],
                    "contact_mgr_owner":alice,
                }),
            )
            .await
            .unwrap(),
        )
        .unwrap();
        assert_eq!(result.input, input);
        assert_eq!(result.input_kind, buckyos_api::LookupInputKind::Name);
        assert!(result.error.is_none());
        assert_eq!(result.candidates.len(), 1);
        let candidate = &result.candidates[0];
        assert_eq!(candidate.did, remote);
        assert_eq!(candidate.kind, LookupKind::User);
        assert_eq!(candidate.name.as_deref(), Some("lurenpluto"));
        assert_eq!(candidate.section, buckyos_api::LookupSection::Resolved);
        assert_eq!(
            candidate.reachability.state,
            buckyos_api::ReachabilityState::Routable
        );
        assert_eq!(
            candidate.reachability.zone.as_deref(),
            Some("lurenpluto.web3.buckyos.ai")
        );
        assert!(!candidate.relation.is_contact);
        assert!(contact(&c, &alice, &remote).await.is_none());
    }
}

struct Verifier;

#[async_trait::async_trait]
impl SessionTokenVerifier for Verifier {
    async fn authorize(&self, _: &str, resource: &str, _: &str) -> Result<(), RPCErrors> {
        if resource.ends_with("/contact_tags/aiworkspace") {
            return Err(RPCErrors::NoPermission("rbac".into()));
        }
        Ok(())
    }
    async fn verify(&self, t: &str) -> Result<RPCSessionToken, RPCErrors> {
        let mut t = RPCSessionToken::from_string(t)?;
        t.verify_by_key(&DecodingKey::from_ed_components(ZONE_A_DEVICE).unwrap())?;
        Ok(t)
    }
    async fn resolve_user_did(&self, id: &str) -> Result<DID, RPCErrors> {
        DID::from_str(id).map_err(|e| RPCErrors::ParseRequestError(e.to_string()))
    }
    async fn zone_agent(&self, _: &DID) -> Result<Option<ZoneAgentInfo>, RPCErrors> {
        Ok(None)
    }
}

/// `Verifier` answering account state from what a test sets now, as the
/// production verifier reads system-config at request time.
struct AccountsVerifier {
    accounts: std::sync::Mutex<HashMap<String, buckyos_api::UserSettings>>,
    groups: buckyos_api::UserGroupDirectory,
    unavailable: std::sync::atomic::AtomicBool,
}

impl AccountsVerifier {
    fn new(
        accounts: &[(&DID, buckyos_api::UserType, &[&str])],
        groups: buckyos_api::UserGroupDirectory,
    ) -> Self {
        let accounts = accounts
            .iter()
            .map(|(did, user_type, user_groups)| {
                let user_id = did.id.split('.').next().unwrap().to_string();
                let settings = serde_json::from_value(json!({
                    "user_id": user_id, "type": user_type.as_str(), "password": "",
                    "state": "active", "res_pool_id": "default", "groups": user_groups,
                }))
                .unwrap();
                (user_id, settings)
            })
            .collect();
        Self {
            accounts: std::sync::Mutex::new(accounts),
            groups,
            unavailable: Default::default(),
        }
    }

    fn read_now(&self) -> Result<(), RPCErrors> {
        if self.unavailable.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(RPCErrors::ReasonError("system-config unavailable".into()));
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl SessionTokenVerifier for AccountsVerifier {
    async fn authorize(&self, token: &str, resource: &str, action: &str) -> Result<(), RPCErrors> {
        Verifier.authorize(token, resource, action).await
    }
    async fn verify(&self, t: &str) -> Result<RPCSessionToken, RPCErrors> {
        Verifier.verify(t).await
    }
    async fn resolve_user_did(&self, id: &str) -> Result<DID, RPCErrors> {
        Verifier.resolve_user_did(id).await
    }
    async fn zone_agent(&self, _: &DID) -> Result<Option<ZoneAgentInfo>, RPCErrors> {
        Ok(None)
    }
    async fn account_settings(
        &self,
        user_id: &str,
    ) -> Result<Option<buckyos_api::UserSettings>, RPCErrors> {
        self.read_now()?;
        Ok(self.accounts.lock().unwrap().get(user_id).cloned())
    }
    async fn user_groups(&self) -> Result<buckyos_api::UserGroupDirectory, RPCErrors> {
        self.read_now()?;
        Ok(self.groups.clone())
    }
}

fn token_context(sub: &str, kind: TokenPrincipalKind, holder: &str) -> RPCContext {
    signed_context(sub, kind, AuthTarget::system(SystemServiceId::parse(holder).unwrap()))
}

fn signed_context(sub: &str, kind: TokenPrincipalKind, target: AuthTarget) -> RPCContext {
    let mut token = RPCSessionToken {
        token_type: RPCSessionTokenType::JWT,
        token: None,
        aud: None,
        exp: Some(buckyos_kit::buckyos_get_unix_timestamp() + 3600),
        iss: Some(buckyos_api::VERIFY_HUB_UNIQUE_ID.into()),
        jti: None,
        sub: Some(sub.to_string()),
        appid: None,
        sudo: false,
        extra: HashMap::new(),
    };
    bind_token_principal_kind(&mut token, kind);
    bind_token_target(
        &mut token,
        &target,
        TokenUse::Session,
    )
    .unwrap();
    let key = EncodingKey::from_ed_pem(ZONE_A_KEY.as_bytes()).unwrap();
    RPCContext {
        token: Some(token.generate_jwt(None, &key).unwrap()),
        from_ip: Some("127.0.0.1".parse().unwrap()),
        ..Default::default()
    }
}

#[tokio::test]
async fn bound_agent_subject_and_app_use_the_owners_contacts_and_notifications() {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct AgentVerifier {
        owner: DID,
        agent: DID,
        writable: AtomicBool,
    }
    #[async_trait::async_trait]
    impl SessionTokenVerifier for AgentVerifier {
        async fn verify(&self, token: &str) -> Result<RPCSessionToken, RPCErrors> {
            Verifier.verify(token).await
        }
        async fn authorize(&self, _: &str, resource: &str, _: &str) -> Result<(), RPCErrors> {
            assert!(resource.ends_with("/contacts") || resource == "obj://msg-center/notify");
            Ok(())
        }
        async fn resolve_user_did(&self, id: &str) -> Result<DID, RPCErrors> {
            Ok(user(id, "z.example"))
        }
        async fn zone_agent(&self, did: &DID) -> Result<Option<ZoneAgentInfo>, RPCErrors> {
            Ok((did == &self.agent).then(|| ZoneAgentInfo {
                owner: self.owner.clone(),
                allow_group: false,
            }))
        }
        async fn authorize_agent_contact_update(
            &self,
            token: &str,
            agent: &DID,
            owner: &DID,
        ) -> Result<(), RPCErrors> {
            self.verify(token).await?;
            assert_eq!((agent, owner), (&self.agent, &self.owner));
            self.writable
                .load(Ordering::SeqCst)
                .then_some(())
                .ok_or_else(|| RPCErrors::NoPermission("read-only agent".into()))
        }
    }
    let alice = user("alice", "z.example");
    let bob = user("bob", "z.example");
    let agent = user("jarvis", "z.example");
    let (c, _tmp) = open(
        "owner-contacts",
        "z.example",
        &[alice.clone(), bob.clone(), agent.clone()],
    )
    .await;
    c.set_notify_identity(hub(), Some("z.example".into()));
    c.directory.set(StaticDirectory::with(vec![]));
    c.upsert_zone_user_contacts(
        vec![crate::contact_mgr::ZoneUserContactSeed {
            did: bob.clone(),
            name: "Bob".into(),
            avatar: None,
            note: None,
            bindings: vec![],
            tags: vec![],
        }],
        Some(alice.clone()),
    )
    .await
    .unwrap();
    let verifier = Arc::new(AgentVerifier {
        owner: alice.clone(),
        agent: agent.clone(),
        writable: AtomicBool::new(true),
    });
    c.set_token_verifier(verifier.clone());
    let target = AuthTarget::app("jarvis.z.example@alice".parse().unwrap());
    for (ctx, label) in [
        (
            signed_context(&agent.to_string(), TokenPrincipalKind::Agent, target.clone()),
            "did",
        ),
        (
            token_context(&agent.to_string(), TokenPrincipalKind::Agent, "control-panel"),
            "did-panel",
        ),
        (signed_context("alice", TokenPrincipalKind::App, target), "app"),
    ] {
        let lookup = |owner: &DID| {
            c.contact_ext_rpc(
                "contact.lookup",
                json!({"input":"Bob","contact_mgr_owner":owner}),
                ctx.clone(),
            )
        };
        assert_eq!(
            lookup(&alice).await.unwrap()["candidates"][0]["did"],
            bob.to_string()
        );
        assert!(lookup(&bob).await.is_err());
        let update = |owner: &DID| {
            c.handle_update_contact(
                bob.clone(),
                buckyos_api::ContactPatch {
                    note: Some(label.into()),
                    ..Default::default()
                },
                Some(owner.clone()),
                ctx.clone(),
            )
        };
        verifier.writable.store(true, Ordering::SeqCst);
        assert_eq!(update(&alice).await.unwrap().note.as_deref(), Some(label));
        assert!(update(&bob).await.is_err());
        assert!(matches!(
            c.handle_update_contact(bob.clone(), Default::default(), None, ctx.clone())
                .await,
            Err(RPCErrors::NoPermission(_))
        ));
        verifier.writable.store(false, Ordering::SeqCst);
        assert!(matches!(update(&alice).await, Err(RPCErrors::NoPermission(_))));
        assert!(lookup(&alice).await.is_ok());
        verifier.writable.store(true, Ordering::SeqCst);
        let mut projection = crate::contact_mgr::ContactProjection::default();
        projection.read_only_owners.insert(alice.to_string());
        c.contact_mgr.set_projection(projection);
        assert!(matches!(update(&alice).await, Err(RPCErrors::NoPermission(_))));
        c.contact_mgr.set_projection(Default::default());
        let send = |user| {
            c.handle_notify(
                buckyos_api::METHOD_NOTIFY_SEND,
                json!(buckyos_api::NotifySendReq::notice(
                    user,
                    "Owner notice",
                    "",
                    label
                )),
                ctx.clone(),
            )
        };
        let sent = send("alice").await.unwrap();
        assert_eq!(sent["source"]["agent_did"], agent.to_string());
        assert!(send("bob").await.is_err());
    }
}

#[tokio::test]
async fn tags_are_written_only_by_their_owner() {
    let zone = "z.example";
    let alice = user("alice", zone);
    let bob = user("bob", zone);
    let (c, _tmp) = open("tags", zone, &[alice.clone(), bob.clone()]).await;
    c.set_token_verifier(Arc::new(Verifier));
    let as_alice = token_context(&alice.to_string(), TokenPrincipalKind::User, "control-panel");
    let as_bob = token_context(&bob.to_string(), TokenPrincipalKind::User, "control-panel");
    let as_homestation = token_context("ood1", TokenPrincipalKind::System, "homestation");
    let as_workspace = token_context("ood1", TokenPrincipalKind::System, "aiworkspace");
    let tags = |ctx: &RPCContext, add: &str| {
        c.contact_ext_rpc(
            "contact.update_tags",
            json!({"did":bob,"add":[add],"contact_mgr_owner":alice}),
            ctx.clone(),
        )
    };

    let family: Contact = serde_json::from_value(tags(&as_alice, "家人").await.unwrap()).unwrap();
    assert_eq!(family.tags, vec!["家人".to_string()]);
    assert_eq!(family.source, buckyos_api::ContactSource::ManualCreate);
    // her command line writes as she does, not as a service named `buckycli`
    let cli = token_context(&alice.to_string(), TokenPrincipalKind::User, "buckycli");
    tags(&cli, "家人").await.unwrap();
    for reserved in ["zone_user", "homestation.following", "buckycli.pinned"] {
        assert!(tags(&as_alice, reserved).await.is_err(), "{reserved}");
        assert!(tags(&cli, reserved).await.is_err(), "{reserved}");
    }
    assert!(tags(&as_bob, "家人").await.is_err());
    let following: Contact =
        serde_json::from_value(tags(&as_homestation, "homestation.following").await.unwrap()).unwrap();
    assert!(following.tags.iter().any(|t| t == "homestation.following"));
    assert!(tags(&as_homestation, "家人").await.is_err());
    assert!(tags(&as_homestation, "aiworkspace.pinned").await.is_err());
    assert!(tags(&as_workspace, "aiworkspace.pinned").await.is_err());
    let removed: Contact = serde_json::from_value(
        c.contact_ext_rpc(
            "contact.update_tags",
            json!({"did":bob,"remove":["homestation.following"],"contact_mgr_owner":alice}),
            as_homestation.clone(),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(removed.tags, vec!["家人".to_string()]);
}

/// Two msg-center instances stand for two Zones: a request and its answer
/// travel as signed messages without any configured route or Bearer token.
#[tokio::test]
async fn friend_request_and_chat_cross_two_zones() {
    let alice = user("alice", "a.example");
    let bob = user("bob", "b.example");
    let device_a = ZONE_A.device();
    let device_b = ZONE_B.device();
    let (a, _ta) = open("zone-a", "a.example", &[alice.clone()]).await;
    let (b, _tb) = open("zone-b", "b.example", &[bob.clone()]).await;
    let directory = StaticDirectory::with(vec![
        (alice.clone(), LookupKind::User, "Alice", "a.example"),
        (bob.clone(), LookupKind::User, "Bob", "b.example"),
        (user("ghost", "b.example"), LookupKind::User, "Ghost", "b.example"),
    ]);
    a.directory.set(directory.clone());
    b.directory.set(directory.clone());
    let documents = Arc::new(documents(&[
        (&ZONE_A, vec![alice.clone()]),
        (&ZONE_B, vec![bob.clone(), user("ghost", "b.example")]),
    ]));
    let (url_a, _url_b, _sa, _sb) = link(&a, &b, &documents).await;

    let sent = send_request(&a, &alice, &bob).await.request.unwrap();
    assert_eq!(
        sent.delivery.as_ref().map(|d| d.state),
        Some(buckyos_api::FriendDeliveryState::Pending)
    );
    assert_eq!(pump(&a).await, 1);
    assert_eq!(
        requests(&a, &alice).await[0].delivery.as_ref().map(|d| d.state),
        Some(buckyos_api::FriendDeliveryState::Delivered)
    );
    assert_eq!(friend_state(&b, &bob, &alice).await, FriendState::IncomingPending);
    assert_eq!(dm_records(&b, &bob, &alice, MailboxKind::RequestBox).await, 1);
    let incoming = requests(&b, &bob).await;
    assert_eq!(incoming[0].peer_name.as_deref(), None);

    respond(&b, &bob, &incoming[0].request_id, "accept").await;
    assert_eq!(pump(&b).await, 1);
    assert_eq!(friend_state(&a, &alice, &bob).await, FriendState::Friend);
    assert_eq!(friend_state(&b, &bob, &alice).await, FriendState::Friend);

    // Replaying the delivered request changes nothing on the receiver.
    let jwt = a
        .msg_box_db
        .get_msg_jwt(&ndn_lib::ObjId::new(sent.msg_id.as_deref().unwrap()).unwrap())
        .await
        .unwrap()
        .unwrap();
    let route = crate::cyfs_dispatch::auto_route(&a, &bob).await.unwrap();
    let msg = a
        .load_message(&ndn_lib::ObjId::new(sent.msg_id.as_deref().unwrap()).unwrap())
        .await
        .unwrap();
    let replay = crate::cyfs_dispatch::send(Some(&a), &route, &msg, Some(&jwt), &ndn_lib::NamedObject::gen_obj_id(&msg).0)
        .await
        .unwrap();
    assert!(replay.ok);
    assert_eq!(requests(&b, &bob).await.len(), 1);

    // Ordinary chat now crosses too and lands in the INBOX (friends).
    a.register_local_recipients([bob.clone()]);
    let chat = MsgObject {
        from: bob.clone(),
        to: vec![alice.clone()],
        kind: MsgObjKind::Chat,
        created_at_ms: MessageCenter::now_ms(),
        content: MsgContent {
            content: "hello across zones".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let post = b.post_send_internal(chat, None).await.unwrap();
    assert!(post.ok, "{:?}", post.reason);
    assert_eq!(pump(&b).await, 1);
    assert_eq!(dm_records(&a, &alice, &bob, MailboxKind::Inbox).await, 1);

    // Nothing gets in without a session of the receiving Zone.
    let unsigned = MsgObject {
        from: bob.clone(),
        to: vec![alice.clone()],
        kind: MsgObjKind::Chat,
        created_at_ms: MessageCenter::now_ms(),
        ..Default::default()
    };
    let (id, body) = ndn_lib::NamedObject::gen_obj_id(&unsigned);
    let refused = reqwest::Client::new()
        .put(format!("{url_a}{}", crate::cyfs_dispatch::user_inbox_path(&alice)))
        .header("host", "a.example")
        .header("content-type", "application/cyfs-named-object+json")
        .header(ndn_lib::CYFS_HEADER_OBJ_ID, id.to_string())
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 401);

    // Zone B serves the agreed path only for the users it hosts.
    let ghost = user("ghost", "b.example");
    let to_ghost = MsgObject {
        from: alice.clone(),
        to: vec![ghost.clone()],
        kind: MsgObjKind::Chat,
        created_at_ms: MessageCenter::now_ms(),
        ..Default::default()
    };
    let signed = to_ghost
        .to_jwt(
            &EncodingKey::from_ed_pem(ZONE_A_KEY.as_bytes()).unwrap(),
            &format!("{}#main_key", device_a.to_string()),
        )
        .unwrap();
    let report = crate::cyfs_dispatch::send(
        Some(&a),
        &crate::cyfs_dispatch::auto_route(&a, &ghost).await.unwrap(),
        &to_ghost,
        Some(&signed),
        &ndn_lib::NamedObject::gen_obj_id(&to_ghost).0,
    )
    .await
    .unwrap();
    assert!(!report.ok);

    // A device of another Zone cannot sign for Alice, even inside Alice's session.
    let forged = MsgObject {
        from: alice.clone(),
        to: vec![bob.clone()],
        kind: MsgObjKind::Chat,
        created_at_ms: MessageCenter::now_ms(),
        ..Default::default()
    };
    let wrong = forged
        .to_jwt(
            &EncodingKey::from_ed_pem(ZONE_B_KEY.as_bytes()).unwrap(),
            &format!("{}#main_key", device_b.to_string()),
        )
        .unwrap();
    let report = crate::cyfs_dispatch::send(
        Some(&a),
        &crate::cyfs_dispatch::auto_route(&a, &bob).await.unwrap(),
        &forged,
        Some(&wrong),
        &ndn_lib::NamedObject::gen_obj_id(&forged).0,
    )
    .await
    .unwrap();
    assert!(!report.ok);
}

/// Zone B cannot tell yet which Zone Alice's device belongs to (name service
/// timeout): the login is a retryable refusal, not a custody mismatch, and the
/// next attempt goes through (issue #684).
#[tokio::test]
async fn unresolved_signer_zone_is_retried_not_dead() {
    let z = two_zones("slow-signer").await;
    z.b.custody
        .set(SlowResolver::new(z.documents.clone(), z.device_a.clone(), 1));
    send_request(&z.a, &z.alice, &z.bob).await;

    let refused = pump_once(&z.a).await.unwrap();
    assert_eq!(refused.state, DeliveryState::Wait);
    let error = refused.last_error.unwrap();
    assert!(error.retryable);
    assert_eq!(error.error_code.as_deref(), Some("cross-zone-auth-rejected"));
    assert_eq!(
        requests(&z.a, &z.alice).await[0]
            .delivery
            .as_ref()
            .map(|d| d.state),
        Some(buckyos_api::FriendDeliveryState::Pending)
    );

    assert_eq!(pump(&z.a).await, 1);
    assert_eq!(
        friend_state(&z.b, &z.bob, &z.alice).await,
        FriendState::IncomingPending
    );
}

/// The custody of a signed message is refused only on definite answers; a
/// lookup that timed out leaves it undecided instead of reading as a
/// mismatch (issue #684).
#[tokio::test]
async fn zone_custody_is_undecided_while_a_zone_is_unresolved() {
    use crate::cyfs_dispatch::verify_signed_message_with;
    let z = two_zones("custody").await;
    let msg = MsgObject {
        from: z.alice.clone(),
        to: vec![z.bob.clone()],
        kind: MsgObjKind::Chat,
        created_at_ms: MessageCenter::now_ms(),
        ..Default::default()
    };
    let sign = |zone: &crate::test_cross_zone::TestZone| {
        let signer = zone.signer();
        msg.to_jwt(signer.key(), &signer.kid).unwrap()
    };
    assert!(verify_signed_message_with(&sign(&ZONE_A), &z.b).await.is_ok());
    assert_eq!(
        verify_signed_message_with(&sign(&ZONE_B), &z.b).await.unwrap_err(),
        (http::StatusCode::FORBIDDEN, "signer-mismatch")
    );
    z.b.custody
        .set(SlowResolver::new(z.documents.clone(), z.alice.clone(), 1));
    assert_eq!(
        verify_signed_message_with(&sign(&ZONE_A), &z.b).await.unwrap_err(),
        (http::StatusCode::SERVICE_UNAVAILABLE, "signing-key-unavailable")
    );
}

/// A request whose delivery gave up is queued again when it is sent again.
#[tokio::test]
async fn resending_a_request_requeues_its_dead_delivery() {
    let z = two_zones("requeue").await;
    z.b.custody
        .set(SlowResolver::new(z.documents.clone(), z.device_a.clone(), usize::MAX));
    let sent = send_request(&z.a, &z.alice, &z.bob).await.request.unwrap();
    assert_eq!(pump(&z.a).await, 0);
    assert_eq!(
        requests(&z.a, &z.alice).await[0]
            .delivery
            .as_ref()
            .map(|d| d.state),
        Some(buckyos_api::FriendDeliveryState::Failed)
    );

    z.b.custody.set(z.documents.clone());
    let again = send_request(&z.a, &z.alice, &z.bob).await.request.unwrap();
    assert_eq!(again.request_id, sent.request_id);
    assert_eq!(
        again.delivery.as_ref().map(|d| d.state),
        Some(buckyos_api::FriendDeliveryState::Pending)
    );
    assert_eq!(pump(&z.a).await, 1);
    assert_eq!(
        friend_state(&z.b, &z.bob, &z.alice).await,
        FriendState::IncomingPending
    );
    assert_eq!(requests(&z.b, &z.bob).await.len(), 1);
}

#[tokio::test]
async fn friend_state_cannot_be_bypassed() {
    let zone = "z.example";
    let alice = user("alice", zone);
    let bob = user("bob", zone);
    let (c, _tmp) = open("bypass", zone, &[alice.clone(), bob.clone()]).await;

    // Friend messages are built by the contact RPCs only.
    let forged = MsgObject {
        from: alice.clone(),
        to: vec![bob.clone()],
        kind: MsgObjKind::Operation,
        created_at_ms: MessageCenter::now_ms(),
        content: MsgContent {
            machine: Some(ndn_lib::MachineContent {
                intent: Some(buckyos_api::FRIEND_INTENT.into()),
                data: serde_json::from_value(json!({"action":"request","request_id":"forged"})).unwrap(),
            }),
            ..Default::default()
        },
        ..Default::default()
    };
    let error = c
        .handle_post_send(forged, None, RPCContext::default())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("friend-messages-use-contact-rpc"));

    // Imported groupings keep only user tags.
    c.handle_import_contacts(
        vec![buckyos_api::ImportContactEntry {
            name: "Imported".into(),
            avatar: None,
            note: None,
            bindings: vec![buckyos_api::AccountBinding {
                platform: "email".into(),
                account_id: "imported@example.com".into(),
                display_id: "imported@example.com".into(),
                tunnel_instance_id: "email-main".into(),
                account_type: String::new(),
                endpoint_did: None,
                last_active_at: 1,
                meta: HashMap::new(),
            }],
            tags: vec!["家人".into(), "zone_user".into(), "homestation.following".into()],
        }],
        Some(false),
        Some(alice.clone()),
        RPCContext::default(),
    )
    .await
    .unwrap();
    let imported = c
        .contact_mgr
        .list_contacts(ContactQuery { keyword: Some("Imported".into()), ..Default::default() }, Some(alice.clone()))
        .await
        .unwrap();
    assert_eq!(imported[0].tags, vec!["家人".to_string()]);

    // Blocking through update_contact settles the pending request too.
    let pending = send_request(&c, &bob, &alice).await.request.unwrap();
    c.handle_update_contact(
        bob.clone(),
        buckyos_api::ContactPatch {
            access_level: Some(AccessGroupLevel::Block),
            ..Default::default()
        },
        Some(alice.clone()),
        RPCContext::default(),
    )
    .await
    .unwrap();
    let mine = requests(&c, &alice).await;
    assert!(mine
        .iter()
        .any(|r| r.request_id == pending.request_id && r.state == buckyos_api::FriendRequestState::Ignored));
    assert_eq!(friend_state(&c, &alice, &bob).await, FriendState::None);
}

// ---------------------------------------------------------------------------
// Contact projection, address book edit rights and personal inboxes
// (product/users_and_agents/UserType.md).
// ---------------------------------------------------------------------------

fn customer_service_groups(rules: bool) -> buckyos_api::UserGroupDirectory {
    let group = |id: &str| buckyos_api::UserGroup {
        group_id: id.into(),
        name: id.into(),
        description: None,
        updated_by: "alice".into(),
        created_at: 1,
        updated_at: 1,
    };
    let mut rules_list = buckyos_api::default_contact_projection_rules();
    if rules {
        rules_list.push(buckyos_api::ContactProjectionRule::new(
            "group:customer".parse().unwrap(),
            "group:service".parse().unwrap(),
        ));
    }
    buckyos_api::UserGroupDirectory {
        groups: vec![group("customer"), group("service")],
        projections: Some(buckyos_api::ContactProjectionConfig {
            rules: rules_list,
            updated_by: "alice".into(),
            updated_at: 1,
        }),
    }
}

async fn listed(c: &MessageCenter, owner: &DID) -> Vec<Contact> {
    c.handle_list_contacts(ContactQuery::default(), Some(owner.clone()), RPCContext::default())
        .await
        .unwrap()
}

fn dids(contacts: &[Contact]) -> Vec<String> {
    let mut dids: Vec<String> = contacts.iter().map(|c| c.did.to_string()).collect();
    dids.sort();
    dids
}

#[tokio::test]
async fn default_projection_lets_admins_and_users_see_each_other_but_not_limited() {
    use buckyos_api::UserType;
    let zone = "z.example";
    let (alice, bob, carol) = (user("alice", zone), user("bob", zone), user("carol", zone));
    let (c, _tmp) = open("projection-default", zone, &[]).await;
    let directory = crate::test_zone_directory(
        &[
            (&alice, UserType::Admin, &[]),
            (&bob, UserType::User, &[]),
            (&carol, UserType::Limited, &[]),
        ],
        Default::default(),
    );
    crate::apply_zone_directory(&c, &directory)
        .await
        .unwrap();
    assert_eq!(dids(&listed(&c, &alice).await), vec![bob.to_string()]);
    assert_eq!(dids(&listed(&c, &bob).await), vec![alice.to_string()]);
    assert!(listed(&c, &carol).await.is_empty());
    let projected = contact(&c, &alice, &bob).await.unwrap();
    assert_eq!(projected.projected_from, vec!["type:user".to_string()]);
    assert!(projected.tags.iter().any(|t| t == "type:user"));
    assert_eq!(projected.friend_state, FriendState::Friend);
    assert_eq!(projected.access_level, AccessGroupLevel::Allow);
    // Nothing lands in the owners' own stores.
    let raw = c
        .contact_mgr
        .projection()
        .by_owner
        .get(&alice.to_string())
        .map(|entries| entries.len());
    assert_eq!(raw, Some(1));
    c.contact_mgr.set_projection(Default::default());
    assert!(listed(&c, &alice).await.is_empty());
    // Only accounts with a personal inbox are local recipients.
    assert!(c.is_local_recipient(&alice) && c.is_local_recipient(&bob));
    assert!(!c.is_local_recipient(&carol));
}

#[tokio::test]
async fn customer_group_is_seen_by_service_group_one_way_and_leaves_no_residue() {
    use buckyos_api::UserType;
    let zone = "z.example";
    let (svc, cust) = (user("svc", zone), user("cust", zone));
    let (c, _tmp) = open("projection-groups", zone, &[]).await;
    let accounts: [(&DID, UserType, &[&str]); 2] = [
        (&svc, UserType::User, &["service"]),
        (&cust, UserType::Limited, &["customer"]),
    ];
    crate::apply_zone_directory(
        &c,
        &crate::test_zone_directory(&accounts, customer_service_groups(true)),
    )
    .await
    .unwrap();
    let seen = listed(&c, &svc).await;
    assert_eq!(dids(&seen), vec![cust.to_string()]);
    assert_eq!(seen[0].projected_from, vec!["group:customer".to_string()]);
    assert!(listed(&c, &cust).await.is_empty());

    // Read only: no removal, no rename, no merge; a note is the owner's own.
    for method in ["contact.remove_contact"] {
        let error = rpc(&c, method, json!({"did":cust,"contact_mgr_owner":svc}))
            .await
            .unwrap_err();
        assert!(matches!(error, RPCErrors::NoPermission(_)), "{error}");
    }
    let rename = c
        .handle_update_contact(
            cust.clone(),
            buckyos_api::ContactPatch {
                name: Some("Renamed".into()),
                ..Default::default()
            },
            Some(svc.clone()),
            RPCContext::default(),
        )
        .await;
    assert!(matches!(rename, Err(RPCErrors::NoPermission(_))));
    let noted = c
        .handle_update_contact(
            cust.clone(),
            buckyos_api::ContactPatch {
                note: Some("VIP".into()),
                ..Default::default()
            },
            Some(svc.clone()),
            RPCContext::default(),
        )
        .await
        .unwrap();
    assert_eq!(noted.note.as_deref(), Some("VIP"));
    assert_eq!(noted.projected_from, vec!["group:customer".to_string()]);

    // Removing the rule removes the projected entry; the owner's note record
    // stays as an ordinary contact without the Zone's tags.
    crate::apply_zone_directory(
        &c,
        &crate::test_zone_directory(&accounts, customer_service_groups(false)),
    )
    .await
    .unwrap();
    let after = listed(&c, &svc).await;
    assert_eq!(dids(&after), vec![cust.to_string()]);
    assert!(after[0].projected_from.is_empty());
    assert!(!after[0].tags.iter().any(|t| t.starts_with("group:")));
    rpc(&c, "contact.remove_contact", json!({"did":cust,"contact_mgr_owner":svc}))
        .await
        .unwrap();
    assert!(listed(&c, &svc).await.is_empty());
}

#[tokio::test]
async fn owner_without_edit_right_sees_only_the_projection_and_cannot_write() {
    use buckyos_api::UserType;
    let zone = "z.example";
    let (svc, cust) = (user("svc", zone), user("cust", zone));
    let stranger = DID::new("web", "nora.other.example");
    let (c, _tmp) = open("projection-read-only", zone, &[]).await;
    c.set_token_verifier(Arc::new(Verifier));
    // A Limited service agent: no address book edits by default.
    let accounts: [(&DID, UserType, &[&str]); 2] = [
        (&svc, UserType::Limited, &["service"]),
        (&cust, UserType::Limited, &["customer"]),
    ];
    // The record existed before (e.g. a message from a stranger).
    c.contact_mgr
        .update_contact(
            stranger.clone(),
            buckyos_api::ContactPatch {
                access_level: Some(AccessGroupLevel::Stranger),
                ..Default::default()
            },
            Some(svc.clone()),
        )
        .await
        .unwrap();
    crate::apply_zone_directory(
        &c,
        &crate::test_zone_directory(&accounts, customer_service_groups(true)),
    )
    .await
    .unwrap();
    assert_eq!(dids(&listed(&c, &svc).await), vec![cust.to_string()]);
    let as_svc = token_context(&svc.to_string(), TokenPrincipalKind::User, "control-panel");
    let hidden = c
        .handle_get_contact(stranger.clone(), Some(svc.clone()), as_svc.clone())
        .await
        .unwrap();
    assert!(hidden.is_none());
    let writes = [
        ("contact.update_tags", json!({"did":cust,"add":["vip"],"contact_mgr_owner":svc})),
        ("contact.remove_contact", json!({"did":stranger,"contact_mgr_owner":svc})),
        ("contact.send_friend_request", json!({"did":stranger,"contact_mgr_owner":svc})),
    ];
    for (method, params) in writes {
        let error = c
            .contact_ext_rpc(method, params, as_svc.clone())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("contact-edit-not-allowed"), "{method}: {error}");
    }
    let blocked = c
        .handle_block_contact(cust.clone(), None, Some(svc.clone()), as_svc.clone())
        .await
        .unwrap_err();
    assert!(blocked.to_string().contains("contact-edit-not-allowed"));
}

#[tokio::test]
async fn direct_message_to_an_account_without_inbox_fails_clearly() {
    use buckyos_api::UserType;
    let zone = "z.example";
    let (svc, cust) = (user("svc", zone), user("cust", zone));
    let (c, _tmp) = open("projection-no-inbox", zone, &[]).await;
    let accounts: [(&DID, UserType, &[&str]); 2] = [
        (&svc, UserType::User, &["service"]),
        (&cust, UserType::Limited, &["customer"]),
    ];
    crate::apply_zone_directory(
        &c,
        &crate::test_zone_directory(&accounts, customer_service_groups(true)),
    )
    .await
    .unwrap();
    assert!(c.is_account_without_inbox(&cust));
    assert!(!c.is_local_recipient(&cust));
    let msg = MsgObject {
        from: svc.clone(),
        to: vec![cust.clone()],
        kind: MsgObjKind::Chat,
        content: MsgContent {
            content: "hello".into(),
            ..Default::default()
        },
        created_at_ms: 1,
        ..Default::default()
    };
    let result = c
        .handle_post_send(msg, None, RPCContext::default())
        .await
        .unwrap();
    assert!(!result.ok);
    assert!(result
        .reason
        .as_deref()
        .is_some_and(|reason| reason.starts_with("recipient-has-no-inbox")));
}

#[tokio::test]
async fn membership_check_is_exact_includes_projection_and_is_service_only() {
    use buckyos_api::UserType;
    let zone = "z.example";
    let (svc, cust) = (user("svc", zone), user("cust", zone));
    let (c, _tmp) = open("projection-membership", zone, &[]).await;
    let accounts: [(&DID, UserType, &[&str]); 2] = [
        (&svc, UserType::User, &["service"]),
        (&cust, UserType::Limited, &["customer"]),
    ];
    let verifier = Arc::new(AccountsVerifier::new(&accounts, customer_service_groups(true)));
    c.set_token_verifier(verifier.clone());
    crate::apply_zone_directory(
        &c,
        &crate::test_zone_directory(&accounts, customer_service_groups(true)),
    )
    .await
    .unwrap();
    let check = |ctx: RPCContext, did: &DID, tag: &str| {
        c.contact_ext_rpc(
            "contact.check_membership",
            json!({"owner":svc,"did":did,"tag":tag}),
            ctx,
        )
    };
    let as_workspace = token_context("ood1", TokenPrincipalKind::System, "aiworkspace");
    let yes = check(as_workspace.clone(), &cust, "group:customer").await.unwrap();
    assert_eq!(yes["member"], true);
    let no = check(as_workspace.clone(), &cust, "type:user").await.unwrap();
    assert_eq!(no["member"], false);
    let other = check(as_workspace.clone(), &user("dave", zone), "group:customer").await.unwrap();
    assert_eq!(other["member"], false);
    let as_svc = token_context(&svc.to_string(), TokenPrincipalKind::User, "control-panel");
    assert!(check(as_svc, &cust, "group:customer").await.is_err());

    // `contact.get_contact` (HomeStation audiences) shows the projection as
    // the accounts are now as well.
    let as_homestation = token_context("ood1", TokenPrincipalKind::System, "homestation");
    let viewed = |ctx: RPCContext| c.handle_get_contact(cust.clone(), Some(svc.clone()), ctx);
    let seen = viewed(as_homestation.clone()).await.unwrap().unwrap();
    assert!(seen.tags.iter().any(|t| t == "group:customer"));
    assert_eq!(seen.projected_from, vec!["group:customer".to_string()]);

    // Moving the customer out of the group takes effect on the next check,
    // although no zone sync rebuilt the projection (D-5).
    verifier.accounts.lock().unwrap().get_mut("cust").unwrap().groups.clear();
    let stale = viewed(as_homestation.clone()).await.unwrap().unwrap();
    assert!(!stale.tags.iter().any(|t| t == "group:customer" || t == "zone_user"));
    assert!(stale.projected_from.is_empty());
    assert_eq!(c.contact_mgr.projection().by_owner.len(), 1);
    let moved = check(as_workspace.clone(), &cust, "group:customer").await.unwrap();
    assert_eq!(moved["member"], false);
    // State that cannot be read now is a denial, never the last answer.
    verifier
        .unavailable
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let error = check(as_workspace.clone(), &cust, "group:customer")
        .await
        .unwrap_err();
    assert_eq!(
        buckyos_api::AccessDenial::from_rpc_error(&error).map(|d| d.reason),
        Some(buckyos_api::DenyReason::AuthorizationUnavailable)
    );
    verifier.accounts.lock().unwrap().get_mut("cust").unwrap().groups = vec!["customer".into()];
    let unreadable = viewed(as_homestation).await.unwrap().unwrap();
    assert!(unreadable.projected_from.is_empty());
    assert!(!unreadable.tags.iter().any(|t| t.starts_with("group:")));
    // Store tags are answered from the store as before.
    let user_tag = check(as_workspace, &cust, "vip").await.unwrap();
    assert_eq!(user_tag["member"], false);
}

#[tokio::test]
async fn external_users_reach_group_paths_only() {
    let zone = "z.example";
    let remote = DID::new("web", "bob.other.example");
    let (c, _tmp) = open("projection-external", zone, &[]).await;
    c.set_token_verifier(Arc::new(Verifier));
    let mut ctx = token_context(&remote.to_string(), TokenPrincipalKind::User, "control-panel");
    {
        let mut token = RPCSessionToken::from_string(ctx.token.as_deref().unwrap()).unwrap();
        buckyos_api::bind_token_external(&mut token);
        let key = EncodingKey::from_ed_pem(ZONE_A_KEY.as_bytes()).unwrap();
        ctx.token = Some(token.generate_jwt(None, &key).unwrap());
    }
    let groups = c
        .group_rpc("group.list_by_member", json!({}), ctx.clone())
        .await
        .unwrap();
    assert!(groups.is_object());
    let inbox = MailboxAddress::new(remote.clone(), None).unwrap();
    let personal = c
        .handle_peek_box(inbox, MailboxKind::Inbox, None, None, None, ctx.clone())
        .await;
    assert!(matches!(personal, Err(RPCErrors::NoPermission(_))));
    let contacts = c
        .handle_list_contacts(ContactQuery::default(), Some(remote.clone()), ctx.clone())
        .await;
    assert!(matches!(contacts, Err(RPCErrors::NoPermission(_))));
    let system = c
        .handle_list_contacts(ContactQuery::default(), None, ctx)
        .await;
    assert!(matches!(system, Err(RPCErrors::NoPermission(_))));
}

#[tokio::test]
async fn users_do_not_see_zone_accounts_through_the_system_scope() {
    use buckyos_api::UserType;
    let zone = "z.example";
    let (alice, carol) = (user("alice", zone), user("carol", zone));
    let (c, _tmp) = open("projection-system-scope", zone, &[]).await;
    c.set_token_verifier(Arc::new(Verifier));
    let directory = crate::test_zone_directory(
        &[(&alice, UserType::User, &[]), (&carol, UserType::Limited, &[])],
        Default::default(),
    );
    crate::apply_zone_directory(&c, &directory)
        .await
        .unwrap();
    assert_eq!(listed_system(&c, RPCContext::default()).await.len(), 2);
    let as_alice = token_context(&alice.to_string(), TokenPrincipalKind::User, "control-panel");
    assert!(listed_system(&c, as_alice.clone()).await.is_empty());
    let hidden = c
        .handle_get_contact(carol.clone(), None, as_alice)
        .await
        .unwrap();
    assert!(hidden.is_none());
}

async fn listed_system(c: &MessageCenter, ctx: RPCContext) -> Vec<Contact> {
    c.handle_list_contacts(ContactQuery::default(), None, ctx)
        .await
        .unwrap()
}

/// The inbox takes a message only from the sender its session names, only
/// for a session opened to `msg_inbox`, and only a session of its own Zone.
#[tokio::test]
async fn inbox_takes_only_the_sender_its_session_names() {
    use buckyos_api::{SessionCeiling, SessionScope};
    use http_body_util::{BodyExt, Full};
    let z = two_zones("inbox-session").await;
    let put = |token: String, from: &DID| {
        let msg = MsgObject {
            from: from.clone(),
            to: vec![z.bob.clone()],
            kind: MsgObjKind::Chat,
            created_at_ms: MessageCenter::now_ms(),
            ..Default::default()
        };
        let (id, body) = ndn_lib::NamedObject::gen_obj_id(&msg);
        http::Request::builder()
            .method("PUT")
            .uri(crate::cyfs_dispatch::user_inbox_path(&z.bob))
            .header("host", "b.example")
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", ndn_lib::CYFS_CONTENT_TYPE_NAMED_OBJECT_JSON)
            .header(ndn_lib::CYFS_HEADER_OBJ_ID, id.to_string())
            .body(Full::new(bytes::Bytes::from(body)).map_err(|e| match e {}).boxed())
            .unwrap()
    };
    let session = |zone, scopes: Vec<SessionScope>| {
        crate::test_cross_zone::mint(
            zone,
            &z.alice.to_string(),
            &SessionCeiling::restricted(scopes),
            buckyos_api::TokenUse::Session,
        )
    };
    let inbox = vec![SessionScope::MsgInbox];
    let status = |response: http::Response<_>| response.status();
    let mallory = user("mallory", "a.example");
    assert_eq!(
        status(crate::cyfs_dispatch::serve(&z.b, put(session(&ZONE_B, inbox.clone()), &mallory)).await),
        http::StatusCode::FORBIDDEN
    );
    assert_eq!(
        status(crate::cyfs_dispatch::serve(&z.b, put(session(&ZONE_B, vec![SessionScope::MsgGroup]), &z.alice)).await),
        http::StatusCode::FORBIDDEN
    );
    assert_eq!(
        status(crate::cyfs_dispatch::serve(&z.b, put(session(&ZONE_A, inbox.clone()), &z.alice)).await),
        http::StatusCode::UNAUTHORIZED
    );
    let accepted = crate::cyfs_dispatch::serve(&z.b, put(session(&ZONE_B, inbox), &z.alice)).await;
    assert_ne!(accepted.status(), http::StatusCode::UNAUTHORIZED);
    assert_ne!(accepted.status(), http::StatusCode::FORBIDDEN);
}

/// V-11: msg-center judges message signers by the shared custody table.
#[tokio::test]
async fn message_signers_follow_the_shared_custody_table() {
    use buckyos_api::custody_cases::{cases, resolver, Outcome};
    let (c, _tmp) = open("custody-table", "target.example", &[]).await;
    c.custody.set(Arc::new(resolver()));
    for case in cases() {
        let msg = MsgObject {
            from: DID::from_str(case.principal).unwrap(),
            to: vec![user("bob", "target.example")],
            kind: MsgObjKind::Chat,
            created_at_ms: 1,
            ..Default::default()
        };
        let jwt = msg
            .to_jwt(
                &EncodingKey::from_ed_pem(case.key_pem.as_bytes()).unwrap(),
                &format!("{}#main_key", case.device),
            )
            .unwrap();
        let outcome = match crate::cyfs_dispatch::verify_signed_message_with(&jwt, &c).await {
            Ok(_) => Outcome::Allowed,
            Err((http::StatusCode::SERVICE_UNAVAILABLE, _)) => Outcome::Retry,
            Err(_) => Outcome::Refused,
        };
        assert_eq!(outcome, case.outcome, "{} for {}", case.device, case.principal);
    }
}

async fn contact_settles(c: &MessageCenter, owner: &DID, peer: &DID, expect: impl Fn(&Contact) -> bool) -> Contact {
    for _ in 0..100 {
        if let Some(found) = contact(c, owner, peer).await.filter(|found| expect(found)) {
            return found;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("contact {} of {} never settled: {:?}", peer.to_string(), owner.to_string(), contact(c, owner, peer).await);
}

#[tokio::test]
async fn contacts_of_other_zones_follow_the_profile_their_zone_publishes() {
    let alice = user("alice", "a.example");
    let bob = user("bob", "b.example");
    let (a, _ta) = open("zone-a", "a.example", &[alice.clone()]).await;
    let (b, _tb) = open("zone-b", "b.example", &[bob.clone()]).await;
    let directory = StaticDirectory::with(vec![
        (alice.clone(), LookupKind::User, "Alice", "a.example"),
        (bob.clone(), LookupKind::User, "Bob", "b.example"),
    ]);
    let set_avatar = |did: &DID, avatar: Option<&str>| {
        directory.0.lock().unwrap().get_mut(&did.to_string()).unwrap().avatar = avatar.map(str::to_string);
    };
    set_avatar(&alice, Some("data:image/png;base64,QTE="));
    set_avatar(&bob, Some("data:image/png;base64,QjE="));
    a.directory.set(directory.clone());
    b.directory.set(directory.clone());
    let documents = Arc::new(documents(&[(&ZONE_A, vec![alice.clone()]), (&ZONE_B, vec![bob.clone()])]));
    let _link = link(&a, &b, &documents).await;

    let too_large = format!("data:image/jpeg;base64,{}", "A".repeat(32 * 1024 - 22));
    a.contact_mgr
        .upsert_zone_user_contacts(
            vec![crate::contact_mgr::ZoneUserContactSeed {
                did: alice.clone(),
                name: "Alice".into(),
                avatar: Some(too_large),
                note: None,
                bindings: Vec::new(),
                tags: Vec::new(),
            }],
            None,
        )
        .await
        .unwrap();
    send_request(&a, &alice, &bob).await;
    assert_eq!(pump(&a).await, 1);
    assert_eq!(requests(&b, &bob).await[0].peer_avatar, None);
    let seen = contact_settles(&b, &bob, &alice, |c| c.avatar.as_deref() == Some("data:image/png;base64,QTE=")).await;
    assert_eq!(seen.avatar.as_deref(), Some("data:image/png;base64,QTE="));
    assert_eq!(seen.name, "Alice");

    let incoming = requests(&b, &bob).await;
    respond(&b, &bob, &incoming[0].request_id, "accept").await;
    assert_eq!(pump(&b).await, 1);
    let seen = contact_settles(&a, &alice, &bob, |c| c.avatar.is_some()).await;
    assert_eq!(seen.avatar.as_deref(), Some("data:image/png;base64,QjE="));
    assert_eq!(seen.name, "Bob");

    set_avatar(&bob, Some("data:image/png;base64,QjI="));
    directory.0.lock().unwrap().get_mut(&bob.to_string()).unwrap().name = Some("Robert".into());
    listed(&a, &alice).await;
    let seen = contact_settles(&a, &alice, &bob, |c| c.avatar.as_deref() == Some("data:image/png;base64,QjI=")).await;
    assert_eq!(seen.name, "Bob");

    set_avatar(&bob, None);
    listed(&a, &alice).await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(contact(&a, &alice, &bob).await.unwrap().avatar.as_deref(), Some("data:image/png;base64,QjI="));

    rpc(&a, "contact.remove_friend", json!({"did": bob, "contact_mgr_owner": alice})).await.unwrap();
    set_avatar(&bob, Some("data:image/png;base64,QjM="));
    listed(&a, &alice).await;
    let seen = contact_settles(&a, &alice, &bob, |c| c.avatar.as_deref() == Some("data:image/png;base64,QjM=")).await;
    assert_eq!(seen.friend_state, FriendState::None);
}

#[tokio::test]
async fn an_acceptance_brings_the_picture_of_who_accepted() {
    let alice = user("alice", "a.example");
    let bob = user("bob", "b.example");
    let (a, _ta) = open("zone-a", "a.example", &[alice.clone()]).await;
    let (b, _tb) = open("zone-b", "b.example", &[bob.clone()]).await;
    let directory = StaticDirectory::with(vec![
        (alice.clone(), LookupKind::User, "Alice", "a.example"),
        (bob.clone(), LookupKind::User, "Bob", "b.example"),
    ]);
    directory.0.lock().unwrap().get_mut(&bob.to_string()).unwrap().avatar = Some("data:image/png;base64,T0xE".into());
    a.directory.set(directory.clone());
    b.directory.set(directory.clone());
    let documents = Arc::new(documents(&[(&ZONE_A, vec![alice.clone()]), (&ZONE_B, vec![bob.clone()])]));
    let _link = link(&a, &b, &documents).await;
    let largest = format!("data:image/jpeg;base64,{}", "B".repeat(32 * 1024 - 23));
    b.contact_mgr
        .upsert_zone_user_contacts(
            vec![crate::contact_mgr::ZoneUserContactSeed {
                did: bob.clone(),
                name: "Bob".into(),
                avatar: Some(largest.clone()),
                note: None,
                bindings: Vec::new(),
                tags: Vec::new(),
            }],
            None,
        )
        .await
        .unwrap();

    send_request(&a, &alice, &bob).await;
    assert_eq!(pump(&a).await, 1);
    let incoming = requests(&b, &bob).await;
    respond(&b, &bob, &incoming[0].request_id, "accept").await;
    assert_eq!(pump(&b).await, 1);
    let seen = contact_settles(&a, &alice, &bob, |c| c.friend_state == FriendState::Friend).await;
    assert_eq!(seen.avatar.as_deref(), Some(largest.as_str()));
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(contact(&a, &alice, &bob).await.unwrap().avatar.as_deref(), Some(largest.as_str()));
}

#[test]
fn a_hint_replaces_an_older_avatar_but_not_a_name_the_owner_gave() {
    let did = user("bob", "b.example");
    let mut contact = Contact {
        name: "My Bob".into(),
        avatar: Some("old".into()),
        ..serde_json::from_value(json!({"did": did, "name": did, "source": "auto_inferred", "is_verified": false,
            "bindings": [], "access_level": "stranger", "created_at": 1, "updated_at": 1})).unwrap()
    };
    crate::friend_service::follow_profile(&mut contact, &buckyos_api::FriendProfileHint { name: Some("Bob".into()), avatar: Some("new".into()) });
    assert_eq!((contact.name.as_str(), contact.avatar.as_deref()), ("My Bob", Some("new")));
    crate::friend_service::follow_profile(&mut contact, &buckyos_api::FriendProfileHint { name: None, avatar: None });
    assert_eq!(contact.avatar.as_deref(), Some("new"));
    contact.name = did.to_string();
    crate::friend_service::follow_profile(&mut contact, &buckyos_api::FriendProfileHint { name: Some("Bob".into()), avatar: None });
    assert_eq!(contact.name, "Bob");
}
