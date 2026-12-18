use crate::group_types::*;
use crate::msg_box_db::MsgBoxDbMgr;
use crate::msg_center::MessageCenter;
use crate::owner_session::{SessionTokenVerifier, ZoneAgentInfo};
use buckyos_api::{
    bind_token_principal_kind, bind_token_target, AccessGroupLevel, AuthTarget, ContactPatch,
    MailboxAddress, MailboxKind, MsgCenterHandler, SystemServiceId, TokenPrincipalKind, TokenUse,
};
use buckyos_http_server::ServerError;
use bytes::Bytes;
use http::{Request, Response, StatusCode};
use http_body_util::{combinators::BoxBody, BodyExt, Full};
use jsonwebtoken::{DecodingKey, EncodingKey};
use kRPC::{RPCContext, RPCSessionToken, RPCSessionTokenType};
use name_lib::DID;
use ndn_lib::{MsgObjKind, MsgObject, MsgRelType, MsgRelation, NamedObject};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use tempfile::{tempdir, TempDir};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub(crate) type TestBody = BoxBody<Bytes, ServerError>;
pub(crate) fn http_body(data: impl Into<Bytes>) -> TestBody {
    Full::new(data.into()).map_err(|e| match e {}).boxed()
}
pub(crate) async fn http_fixture<F, Fut>(handler: F) -> (String, tokio::task::JoinHandle<()>)
where
    F: Fn(Request<TestBody>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Response<TestBody>> + Send,
{
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut raw = vec![];
            let end = loop {
                let mut part = [0_u8; 4096];
                let n = stream.read(&mut part).await.unwrap();
                assert!(n > 0);
                raw.extend_from_slice(&part[..n]);
                if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    break end + 4;
                }
            };
            let headers = String::from_utf8(raw[..end].to_vec()).unwrap();
            let mut lines = headers.split("\r\n");
            let mut first = lines.next().unwrap().split_whitespace();
            let method = first.next().unwrap();
            let uri = first.next().unwrap();
            let mut builder = Request::builder().method(method).uri(uri);
            let mut length = 0;
            for line in lines.filter(|l| !l.is_empty()) {
                let (name, value) = line.split_once(':').unwrap();
                if name.eq_ignore_ascii_case("content-length") {
                    length = value.trim().parse().unwrap();
                }
                builder = builder.header(name, value.trim());
            }
            while raw.len() < end + length {
                let mut part = [0_u8; 4096];
                let n = stream.read(&mut part).await.unwrap();
                assert!(n > 0);
                raw.extend_from_slice(&part[..n]);
            }
            let request = builder
                .body(http_body(raw[end..end + length].to_vec()))
                .unwrap();
            let response = handler(request).await;
            let (parts, body) = response.into_parts();
            let body = body.collect().await.unwrap().to_bytes();
            let mut head = format!(
                "HTTP/1.1 {}\r\nconnection: close\r\ncontent-length: {}\r\n",
                parts.status,
                body.len()
            );
            for (name, value) in &parts.headers {
                if name != "content-length" && name != "connection" {
                    head.push_str(&format!("{}: {}\r\n", name, value.to_str().unwrap()));
                }
            }
            head.push_str("\r\n");
            stream.write_all(head.as_bytes()).await.unwrap();
            stream.write_all(&body).await.unwrap();
        }
    });
    (url, task)
}
async fn host_fixture(c: MessageCenter) -> (String, tokio::task::JoinHandle<()>) {
    http_fixture(move |mut req| {
        let c = c.clone();
        async move {
            crate::group_http::serve(&c, &mut req)
                .await
                .unwrap_or_else(|| {
                    Response::builder()
                        .status(404)
                        .body(http_body("{}"))
                        .unwrap()
                })
        }
    })
    .await
}
fn joined_route(upstream: String, d: &DID) -> crate::group_sync::JoinedGroupRoute {
    crate::group_sync::JoinedGroupRoute {
        owner_did: d.clone(),
        group_did: group(),
        host: "test.example".into(),
        upstream,
        authorization: Some(format!("Bearer {}", context(d).token.unwrap())),
    }
}

const OWNER_KEY:&str="-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJBRONAzbwpIOwm0ugIQNyZJrDXxZF7HoPWAZesMedOr\n-----END PRIVATE KEY-----";
const MEMBER_KEY:&str="-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIF5zplRSY5MsYbBMdbzItH90daUlrx/OflPm8Kp9m2j1\n-----END PRIVATE KEY-----";
const GUEST_KEY:&str="-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIEw6BLpRcM9sEFpKnNdx0iKLC4w3KY+hfShQQJMPy60V\n-----END PRIVATE KEY-----";
fn owner() -> DID {
    DID::new("dev", "T4Quc1L6Ogu4N2tTKOvneV1yYnBcmhP89B_RsuFsJZ8")
}
/// Account names (token subjects) of `member()` and `guest()`.
const MEMBER_ACCOUNT: &str = "member";
const GUEST_ACCOUNT: &str = "guest";
fn member() -> DID {
    DID::new("dev", "mL_tm5diVGGkpt_6WmCZQxUsee4rHacyz7mx7TkKb-0")
}
fn guest() -> DID {
    DID::new("dev", "IpMPQFSbItHA0O4_RkVTraZa11q5SaVY_x6s9wZ3kUM")
}
/// A zone-hosted agent owned by `owner()` that may join groups.
fn agent() -> DID {
    DID::new("dev", "agent-under-test")
}
/// A zone-hosted agent owned by `owner()` whose `allow_group` is off.
fn private_agent() -> DID {
    DID::new("dev", "private-agent-under-test")
}
fn group() -> DID {
    DID::new("web", "support.test.example")
}
fn key(d: &DID) -> EncodingKey {
    EncodingKey::from_ed_pem(
        if *d == owner() {
            OWNER_KEY
        } else if *d == member() {
            MEMBER_KEY
        } else {
            GUEST_KEY
        }
        .as_bytes(),
    )
    .unwrap()
}
fn actor(d: DID) -> GroupActor {
    GroupActor {
        did: d,
        client: Some("messagehub".into()),
        remote: false,
    }
}
struct Verifier {
    imports: std::sync::RwLock<std::collections::HashSet<(String, String)>>,
    agents: HashMap<DID, ZoneAgentInfo>,
}
#[async_trait::async_trait]
impl SessionTokenVerifier for Verifier {
    async fn authorize_imported_attachment(&self, token: &str, id: &ndn_lib::ObjId) -> Result<bool> {
        let caller = self.verify(token).await?.sub.unwrap();
        Ok(self.imports.read().unwrap().contains(&(caller, id.to_string())))
    }
    async fn authorize(&self, _: &str, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
    async fn verify(&self, t: &str) -> Result<RPCSessionToken> {
        let mut t = RPCSessionToken::from_string(t)?;
        t.verify_by_key(&DecodingKey::from_ed_components(&owner().id).unwrap())?;
        Ok(t)
    }
    async fn resolve_user_did(&self, id: &str) -> Result<DID> {
        match id {
            MEMBER_ACCOUNT => Ok(member()),
            GUEST_ACCOUNT => Ok(guest()),
            _ => DID::from_str(id).map_err(invalid),
        }
    }
    async fn zone_agent(&self, d: &DID) -> Result<Option<ZoneAgentInfo>> {
        Ok(self.agents.get(d).cloned())
    }
    async fn sso_settings(&self) -> Result<buckyos_api::SsoSettings> {
        Ok(Default::default())
    }
}
/// `agent()` may join groups; `private_agent()` only when `private_allow_group`.
fn verifier(private_allow_group: bool) -> Arc<Verifier> {
    let info = |allow_group| ZoneAgentInfo {
        owner: owner(),
        allow_group,
    };
    Arc::new(Verifier {
        imports: Default::default(),
        agents: HashMap::from([
            (agent(), info(true)),
            (private_agent(), info(private_allow_group)),
        ]),
    })
}
fn context(d: &DID) -> RPCContext {
    let mut token = RPCSessionToken {
        token_type: RPCSessionTokenType::JWT,
        token: None,
        aud: None,
        exp: Some(buckyos_kit::buckyos_get_unix_timestamp() + 3600),
        iss: Some(buckyos_api::VERIFY_HUB_UNIQUE_ID.into()),
        jti: None,
        sub: Some(d.to_string()),
        appid: Some("messagehub".into()),
        sudo: false,
        extra: HashMap::new(),
    };
    bind_token_principal_kind(&mut token, TokenPrincipalKind::User);
    bind_token_target(
        &mut token,
        &AuthTarget::system(SystemServiceId::parse("msg-center").unwrap()),
        TokenUse::Session,
    )
    .unwrap();
    RPCContext {
        token: Some(token.generate_jwt(None, &key(&owner())).unwrap()),
        from_ip: Some("127.0.0.1".parse().unwrap()),
        ..Default::default()
    }
}
async fn opened(connection: &str) -> MessageCenter {
    let db = MsgBoxDbMgr::open_default_sqlite(connection).await.unwrap();
    let c = MessageCenter::open_with_db(db).await.unwrap();
    c.set_token_verifier(verifier(false));
    c.cyfs_dispatch.write().unwrap().target_zone = Some("test.example".into());
    c.register_local_recipients([owner(), member(), guest(), agent(), private_agent()]);
    c.set_message_hub_did(DID::new("web", "hub.test.example"));
    c
}
async fn center() -> (MessageCenter, TempDir, String) {
    let tmp = tempdir().unwrap();
    let path = format!(
        "sqlite://{}?mode=rwc",
        tmp.path().join("group.db").display()
    );
    (opened(&path).await, tmp, path)
}
async fn call(c: &MessageCenter, d: &DID, m: &str, mut p: Value) -> Result<Value> {
    p["group_did"] = json!(group());
    c.group_rpc(m, p, context(d)).await
}
async fn create(c: &MessageCenter, config: Value) -> Value {
    call(
        c,
        &owner(),
        "group.create",
        json!({"idempotency_key":"create","configuration":config}),
    )
    .await
    .unwrap()
}
/// Exercise the group service's side of registered visitor admission before opening a ticket.
async fn accept_visitor_share(c: &MessageCenter, visitor: &DID) {
    let secret = "resource-scoped-test-credential";
    let mut tx = c.groups.begin(&group()).await.unwrap();
    tx.state.resource_shares.insert("visit".into(), GroupResourceShare {
        creator: tx.state.owner.clone(),
        request: json!({"audience":{"kind":"directed","did":visitor}}),
        secret: secret.into(), url: None, admitted: Default::default(),
    });
    tx.commit().await.unwrap();
    for operation in ["prepare","commit"] {
        let args = json!({"resource_id":format!("{}~visit",group().to_string()),"callback_secret":secret,
                          "operation":operation, "did":visitor,"auth_method":"password"});
        assert_eq!(c.resource_share_callback(&args).await.unwrap()["ok"],true);
    }
}

/// Invite `d` and accept explicitly: without a contact relationship the
/// invitee is a stranger to the inviter, so nothing is accepted automatically.
async fn join(c: &MessageCenter, d: &DID) -> Value {
    let invite = call(c, &owner(), "group.invite_member", json!({"member_did":d}))
        .await
        .unwrap();
    assert_eq!(invite["state"], "invited");
    call(
        c,
        d,
        "group.accept_invitation",
        json!({"invitation_id":invite["invite_id"]}),
    )
    .await
    .unwrap()
}
/// Group invitation notices delivered to `d` in the given box, as the
/// `machine.data` payload of each `buckyos.group_invitation` message.
async fn notices(c: &MessageCenter, d: &DID, from: &DID, kind: MailboxKind) -> Vec<Value> {
    let mailbox = MailboxAddress::new(d.clone(), Some(format!("dm:{}", from.to_string()))).unwrap();
    notices_in(c, &mailbox, kind).await
}
/// What the group itself told `d`, in d's session of the group.
async fn group_notices(c: &MessageCenter, d: &DID) -> Vec<Value> {
    let mailbox = MailboxAddress::new(d.clone(), Some(session_key(&group(), None).unwrap())).unwrap();
    notices_in(c, &mailbox, MailboxKind::Inbox).await
}
async fn notices_in(c: &MessageCenter, mailbox: &MailboxAddress, kind: MailboxKind) -> Vec<Value> {
    let mut out = vec![];
    for record in c
        .msg_box_db
        .list_records(mailbox, &kind, None, false)
        .await
        .unwrap()
    {
        let msg = c.load_message(&record.msg_id).await.unwrap();
        if let Some(machine) = msg
            .content
            .machine
            .filter(|m| m.intent.as_deref() == Some("buckyos.group_invitation"))
        {
            out.push(serde_json::to_value(&machine.data).unwrap());
        }
    }
    out
}
fn message(d: &DID, s: Option<&str>, text: &str, created: u64) -> MsgObject {
    let mut msg = MsgObject {
        from: d.clone(),
        to: vec![group()],
        kind: MsgObjKind::GroupMsg,
        to_session: s.map(str::to_owned),
        created_at_ms: created,
        ..Default::default()
    };
    msg.content.content = text.into();
    msg
}
async fn send(c: &MessageCenter, d: &DID, s: Option<&str>, text: &str, created: u64) -> MsgObject {
    let msg = message(d, s, text, created);
    let r = c
        .accept_group_message(&actor(d.clone()), msg.clone(), None)
        .await
        .unwrap();
    assert!(r.ok, "{:?}", r.reason);
    msg
}

#[tokio::test]
async fn group_creation_is_atomic_idempotent_and_authenticates_the_owner() {
    let (c, _tmp, path) = center().await;
    let p = json!({"group_did":group(),"idempotency_key":"create","sessions":[{"session_id":"announcements","rule_overrides":{"post":{"only":["owner","admin"]}}}]});
    assert!(c
        .group_rpc("group.create", p.clone(), RPCContext::default())
        .await
        .is_err());
    let a = c
        .group_rpc("group.create", p.clone(), context(&owner()))
        .await
        .unwrap();
    let b = c
        .group_rpc("group.create", p.clone(), context(&owner()))
        .await
        .unwrap();
    assert_eq!(a, b);
    let mut mismatch = p.clone();
    mismatch["profile"] = json!({"name":"changed"});
    assert!(c
        .group_rpc("group.create", mismatch, context(&owner()))
        .await
        .is_err());
    let mut forged = p.clone();
    forged["actor_did"] = json!(owner());
    assert!(c
        .group_rpc("group.create", forged, context(&guest()))
        .await
        .is_err());
    let g = c.groups.load(&group()).await.unwrap().unwrap();
    assert_eq!(g.members.len(), 1);
    assert_eq!(g.sessions.len(), 1);
    assert_eq!(g.members[&owner().to_string()].entity_kind, "device");
    drop(c);
    let c = opened(&path).await;
    assert!(c.is_local_recipient(&group()));
    assert_eq!(
        c.groups.load(&group()).await.unwrap().unwrap().group_seq,
        g.group_seq
    );
}

#[tokio::test]
async fn session_isolation_guests_and_explicit_members_survive_restart() {
    let (c, _tmp, path) = center().await;
    create(&c, json!({})).await;
    join(&c, &member()).await;
    call(&c,&owner(),"group.create_session",json!({"session_id":"private / 客服","membership":"explicit","rule_overrides":{"allow_guests":true}})).await.unwrap();
    let missing = c
        .accept_group_message(
            &actor(member()),
            message(&member(), Some("private / 客服"), "not allowed", 1),
            None,
        )
        .await
        .unwrap();
    let unknown = c
        .accept_group_message(
            &actor(member()),
            message(&member(), Some("unknown"), "not allowed", 1),
            None,
        )
        .await
        .unwrap();
    assert_eq!(missing.reason, unknown.reason);
    assert_eq!(missing.reason.as_deref(), Some("not-found"));
    call(
        &c,
        &owner(),
        "group.invite_session_guest",
        json!({"session_id":"private / 客服","member_did":guest()}),
    )
    .await
    .unwrap();
    call(
        &c,
        &guest(),
        "group.accept_session_invitation",
        json!({"session_id":"private / 客服"}),
    )
    .await
    .unwrap();
    let list = call(&c, &guest(), "group.list_sessions", json!({}))
        .await
        .unwrap();
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    assert_eq!(list["items"][0]["has_guests"], true);
    assert!(call(&c, &guest(), "group.list_members", json!({}))
        .await
        .is_err());
    let msg = send(&c, &guest(), Some("private / 客服"), "customer", 9000).await;
    assert!(c
        .authorize_group_message(&actor(member()), &msg.gen_obj_id().0)
        .await
        .is_err());
    let mailbox = MailboxAddress::new(group(), Some("private / 客服".into())).unwrap();
    assert!(c
        .handle_list_box_by_time(
            mailbox,
            MailboxKind::GroupInbox,
            None,
            None,
            None,
            None,
            None,
            Some(true),
            context(&member())
        )
        .await
        .is_err());
    let key = session_key(&group(), Some("private / 客服")).unwrap();
    let local = c
        .msg_box_db
        .get_owner_session(&guest(), &key)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(local.binding.unwrap()["authority_did"], json!(group()));
    drop(c);
    let c = opened(&path).await;
    c.authorize_group_message(&actor(guest()), &msg.gen_obj_id().0)
        .await
        .unwrap();
    assert_eq!(
        c.handle_get_message(msg.gen_obj_id().0, context(&guest()))
            .await
            .unwrap()
            .unwrap(),
        msg
    );
}

#[tokio::test]
async fn from_join_history_has_gaps_and_old_session_exclusions_expire_with_epoch() {
    let (c, _tmp, _) = center().await;
    create(&c, json!({"default_session":{"history_before_join":0}})).await;
    let before = send(&c, &owner(), None, "before joining", 100).await;
    join(&c, &member()).await;
    let first = send(&c, &owner(), None, "first epoch", 200).await;
    call(
        &c,
        &owner(),
        "group.create_session",
        json!({"session_id":"team"}),
    )
    .await
    .unwrap();
    call(
        &c,
        &member(),
        "group.leave_session",
        json!({"session_id":"team"}),
    )
    .await
    .unwrap();
    call(&c, &member(), "group.leave", json!({})).await.unwrap();
    let gap = send(&c, &owner(), None, "away", 300).await;
    join(&c, &member()).await;
    let late = send(&c, &owner(), None, "late clock", 1).await;
    let g = c.groups.load(&group()).await.unwrap().unwrap();
    assert_eq!(g.members[&member().to_string()].epoch, 2);
    assert!(g.effective(Some("team"), &member()));
    for (msg, allowed) in [
        (&before, false),
        (&first, true),
        (&gap, false),
        (&late, true),
    ] {
        assert_eq!(
            c.authorize_group_message(&actor(member()), &msg.gen_obj_id().0)
                .await
                .is_ok(),
            allowed
        );
    }
    let mailbox = MailboxAddress::new(group(), None).unwrap();
    let page = c
        .handle_list_box_by_time(
            mailbox,
            MailboxKind::GroupInbox,
            None,
            Some(100),
            None,
            None,
            Some(false),
            Some(true),
            context(&member()),
        )
        .await
        .unwrap();
    let ids: Vec<_> = page.items.iter().map(|i| i.record.msg_id.clone()).collect();
    assert!(ids.contains(&first.gen_obj_id().0));
    assert!(ids.contains(&late.gen_obj_id().0));
    assert!(!ids.contains(&before.gen_obj_id().0));
    assert!(!ids.contains(&gap.gen_obj_id().0));
    assert!(
        g.messages[&late.gen_obj_id().0.to_string()].accepted_at_ms
            >= g.messages[&first.gen_obj_id().0.to_string()].accepted_at_ms
    );
}

#[tokio::test]
async fn new_participants_see_the_configured_number_of_earlier_messages() {
    let (c, _tmp, _) = center().await;
    let created = create(&c, json!({})).await;
    let g = c.groups.load(&group()).await.unwrap().unwrap();
    assert_eq!(g.rules(None).unwrap().history_before_join, DEFAULT_HISTORY_BEFORE_JOIN);
    assert_eq!(DEFAULT_HISTORY_BEFORE_JOIN, 32);
    let config = |revision: &Value, key: &str, keep: u32| {
        json!({"expected_revision":revision,"idempotency_key":key,
               "patch":{"default_session":{"history_before_join":keep}}})
    };
    let three = call(&c, &owner(), "group.apply_config", config(&created["revision"], "three", 3))
        .await
        .unwrap();
    let readable = |d: DID, msg: MsgObject| {
        let c = &c;
        async move { c.authorize_group_message(&actor(d), &msg.gen_obj_id().0).await.is_ok() }
    };
    let mut earlier = vec![];
    for i in 0..6 {
        earlier.push(send(&c, &owner(), None, &format!("earlier {i}"), 100 + i).await);
    }
    // Only standard text messages take a slot: not a reaction, a retraction,
    // the retracted message, a file (even with a caption), a card, a voice
    // note or the group's own events. So the 3 reach back to the third message.
    for (rel, target, text) in [
        (MsgRelType::Reaction, &earlier[5], "+1"),
        (MsgRelType::Redact, &earlier[3], "retract"),
    ] {
        let mut msg = message(&owner(), None, text, 200);
        let mut relation = MsgRelation::new(rel.clone(), target.gen_obj_id().0);
        relation.key = (rel == MsgRelType::Reaction).then(|| "👍".to_owned());
        msg.relates_to = Some(relation);
        assert!(c.accept_group_message(&actor(owner()), msg, None).await.unwrap().ok);
    }
    let file = ndn_lib::build_named_object_by_json("file", &json!({"name":"photo.jpg"})).0;
    let attached = |text: &str, created: u64| {
        let mut msg = message(&owner(), None, text, created);
        msg.content.refs.push(ndn_lib::RefItem {
            role: ndn_lib::RefRole::Output,
            target: ndn_lib::RefTarget::DataObj { obj_id: file.clone(), uri_hint: None },
            label: Some("photo.jpg".into()),
        });
        msg
    };
    let mut card = message(&owner(), None, "pick one", 210);
    card.content.machine = Some(ndn_lib::MachineContent { intent: Some("poll".into()), ..Default::default() });
    let mut voice = attached("[voice]", 220);
    voice.meta.insert("voice".into(), json!({"duration_ms":1200}));
    for msg in [attached("photo with a caption", 230), card, voice] {
        assert!(c.accept_group_message(&actor(owner()), msg, None).await.unwrap().ok);
    }
    join(&c, &member()).await;
    assert!(!readable(member(), earlier[1].clone()).await);
    assert!(readable(member(), earlier[2].clone()).await);
    assert!(readable(member(), earlier[5].clone()).await);

    // Rejoining counts again from the new join, gap included.
    call(&c, &member(), "group.leave", json!({})).await.unwrap();
    let away = send(&c, &owner(), None, "away", 300).await;
    join(&c, &member()).await;
    assert!(readable(member(), away.clone()).await);

    // A new setting applies to later joins only; a Session may set its own.
    call(&c, &owner(), "group.create_session", json!({"session_id":"quiet","rule_overrides":{"history_before_join":0}}))
        .await
        .unwrap();
    let quiet = send(&c, &owner(), Some("quiet"), "before guest", 400).await;
    call(&c, &owner(), "group.apply_config", config(&three["revision"], "one", 1))
        .await
        .unwrap();
    let last = send(&c, &owner(), None, "last before guest", 500).await;
    join(&c, &guest()).await;
    assert!(readable(guest(), last).await);
    assert!(!readable(guest(), away).await);
    assert!(!readable(guest(), quiet).await);
    assert!(readable(member(), earlier[2].clone()).await);

    // Metadata stored before the text check is not read.
    let g = c.groups.load(&group()).await.unwrap().unwrap();
    let mut stored = serde_json::to_value(&g.messages[&earlier[0].gen_obj_id().0.to_string()]).unwrap();
    stored.as_object_mut().unwrap().remove("standard_text");
    assert!(serde_json::from_value::<MessageMeta>(stored).is_err());

    // A group record of another schema version is not read.
    let mut state = serde_json::to_value(&g).unwrap();
    assert!(serde_json::from_value::<GroupState>(state.clone()).is_ok());
    for (version, pre_release) in [(0, true), (2, false)] {
        state["schema_version"] = json!(version);
        let error = serde_json::from_value::<GroupState>(state.clone()).unwrap_err().to_string();
        assert_eq!(
            error.contains(buckyos_api::completed_install::PRE_RELEASE_DATA_HINT),
            pre_release,
            "{error}"
        );
    }
}

#[tokio::test]
async fn messages_are_idempotent_under_concurrency_and_retractions_remove_bodies() {
    let (c, _tmp, path) = center().await;
    create(&c, json!({})).await;
    join(&c, &member()).await;
    let original = message(&member(), None, "original", 123);
    let sender = actor(member());
    let (a, b) = tokio::join!(
        c.accept_group_message(&sender, original.clone(), None),
        c.accept_group_message(&sender, original.clone(), None)
    );
    assert_eq!(a.unwrap(), b.unwrap());
    let original_id = original.gen_obj_id().0;
    let mut edit = message(&member(), None, "edited", 124);
    edit.relates_to = Some(MsgRelation::new(MsgRelType::Edit, original_id.clone()));
    assert!(
        c.accept_group_message(&actor(member()), edit.clone(), None)
            .await
            .unwrap()
            .ok
    );
    let mut redact = message(&owner(), None, "moderated", 125);
    redact.relates_to = Some(MsgRelation::new(MsgRelType::Redact, original_id.clone()));
    assert!(
        c.accept_group_message(&actor(owner()), redact, None)
            .await
            .unwrap()
            .ok
    );
    for id in [original_id.clone(), edit.gen_obj_id().0] {
        assert!(c.groups.object(&id).await.unwrap().unwrap().1.is_none());
        assert!(c.handle_get_message(id, context(&member())).await.is_err());
    }
    let page = c
        .group_inbox(&actor(member()), &group(), None, 0, 100)
        .await
        .unwrap();
    assert!(page["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["obj_id"] == json!(original_id) && i["redacted"] == true));
    let g = c.groups.load(&group()).await.unwrap().unwrap();
    let mut seqs: Vec<_> = g
        .messages
        .values()
        .filter(|m| m.session_id.is_none())
        .map(|m| m.session_seq)
        .collect();
    seqs.sort();
    assert_eq!(seqs, (1..=seqs.len() as u64).collect::<Vec<_>>());
    drop(c);
    let c = opened(&path).await;
    assert!(c
        .groups
        .object(&original_id)
        .await
        .unwrap()
        .unwrap()
        .1
        .is_none());
}

#[tokio::test]
async fn config_revisions_unknown_fields_and_template_tombstones_are_enforced() {
    let (c, _tmp, _) = center().await;
    let first=create(&c,json!({"custom":{"nested":"keep"},"session_templates":{"team":{"membership":"explicit","rules":{}}}})).await;
    let patch = json!({"expected_revision":first["revision"],"idempotency_key":"patch","patch":{"profile":{"name":"Support"},"future":{"enabled":true}}});
    let result = call(&c, &owner(), "group.apply_config", patch.clone())
        .await
        .unwrap();
    assert_eq!(
        call(&c, &owner(), "group.apply_config", patch)
            .await
            .unwrap(),
        result
    );
    let config = call(&c, &owner(), "group.get_config", json!({}))
        .await
        .unwrap();
    assert_eq!(config["custom"]["nested"], "keep");
    assert_eq!(config["future"]["enabled"], true);
    assert!(call(
        &c,
        &owner(),
        "group.apply_config",
        json!({"expected_revision":first["revision"],"idempotency_key":"stale","patch":{}})
    )
    .await
    .is_err());
    let session = call(
        &c,
        &owner(),
        "group.create_session",
        json!({"session_id":"fixed","template":"team"}),
    )
    .await
    .unwrap();
    assert!(call(&c,&owner(),"group.apply_config",json!({"expected_revision":result["revision"],"idempotency_key":"delete-template","patch":{"session_templates":{"team":null}}})).await.is_err());
    call(
        &c,
        &owner(),
        "group.delete_session",
        json!({"session_id":"fixed","expected_revision":session["revision"]}),
    )
    .await
    .unwrap();
    assert!(call(
        &c,
        &owner(),
        "group.create_session",
        json!({"session_id":"fixed"})
    )
    .await
    .is_err());
    assert!(call(
        &c,
        &owner(),
        "group.create_session",
        json!({"session_id":"_reserved"})
    )
    .await
    .is_err());
    assert!(call(
        &c,
        &owner(),
        "group.create_session",
        json!({"rule_overrides":{"allow_guests":true}})
    )
    .await
    .is_err());
}

#[tokio::test]
async fn invite_links_and_approval_cannot_resurrect_removed_members() {
    let (c, _tmp, _) = center().await;
    create(
        &c,
        json!({"membership":{"join_policy":"request_and_approve"}}),
    )
    .await;
    assert!(call(
        &c,
        &guest(),
        "group.accept_invitation",
        json!({"invitation_id":"never-issued"})
    )
    .await
    .is_err());
    let requested = call(&c, &member(), "group.request_join", json!({"role":"owner"}))
        .await
        .unwrap();
    assert_eq!(requested["state"], "pending_admin_approval");
    assert_eq!(
        c.groups.load(&group()).await.unwrap().unwrap().members[&member().to_string()].role,
        GroupRole::Member
    );
    call(
        &c,
        &owner(),
        "group.approve_member",
        json!({"member_did":member()}),
    )
    .await
    .unwrap();
    call(
        &c,
        &owner(),
        "group.remove_member",
        json!({"member_did":member()}),
    )
    .await
    .unwrap();
    assert!(call(
        &c,
        &owner(),
        "group.approve_member",
        json!({"member_did":member()})
    )
    .await
    .is_err());
    call(
        &c,
        &owner(),
        "group.moderate",
        json!({"member_did":member(),"blocked":true}),
    )
    .await
    .unwrap();
    assert!(call(
        &c,
        &owner(),
        "group.invite_member",
        json!({"member_did":member()})
    )
    .await
    .is_err());
    let links = call(
        &c,
        &owner(),
        "group.create_invite_link",
        json!({"max_uses":1}),
    )
    .await
    .unwrap();
    call(
        &c,
        &owner(),
        "group.revoke_invite_link",
        json!({"token":links["token"]}),
    )
    .await
    .unwrap();
    assert!(call(
        &c,
        &guest(),
        "group.request_join",
        json!({"invite":links["token"]})
    )
    .await
    .is_err());
    let requested = call(&c, &guest(), "group.request_join", json!({}))
        .await
        .unwrap();
    assert_eq!(requested["state"], "pending_admin_approval");
    assert_eq!(requested["role"], "member");
}

#[tokio::test]
async fn read_markers_and_change_tokens_are_reader_scoped_and_monotonic() {
    let (c, _tmp, _) = center().await;
    create(&c, json!({"default_session":{"receipts":"readers"}})).await;
    join(&c, &member()).await;
    let m = send(&c, &owner(), None, "hello", 1).await;
    let seq = c.groups.load(&group()).await.unwrap().unwrap().messages
        [&m.gen_obj_id().0.to_string()]
        .session_seq;
    let changed = call(&c, &member(), "group.changes", json!({"limit":1}))
        .await
        .unwrap();
    assert!(changed.get("group_seq").is_none());
    let token = changed["next_token"].as_str().unwrap();
    assert!(token.parse::<u64>().is_err());
    let other = call(&c, &owner(), "group.changes", json!({"since":token}))
        .await
        .unwrap();
    assert_eq!(other["limited"], true);
    call(
        &c,
        &member(),
        "group.update_read_marker",
        json!({"last_read_seq":seq}),
    )
    .await
    .unwrap();
    let old = call(
        &c,
        &member(),
        "group.update_read_marker",
        json!({"last_read_seq":0}),
    )
    .await
    .unwrap();
    assert_eq!(old["last_read_seq"], seq);
    let receipts = call(
        &c,
        &owner(),
        "group.get_read_markers",
        json!({"session_seq":seq}),
    )
    .await
    .unwrap();
    assert_eq!(receipts["count"], 1);
    assert!(call(
        &c,
        &member(),
        "group.update_read_marker",
        json!({"last_read_seq":seq+100})
    )
    .await
    .is_err());
}

#[tokio::test]
async fn group_http_signed_delivery_and_joined_sync_preserve_identity_order_and_read_markers() {
    let (host, _htmp, _) = center().await;
    create(&host, json!({})).await;
    join(&host, &member()).await;
    let sid = "项目 / 计划";
    call(
        &host,
        &owner(),
        "group.create_session",
        json!({"session_id":sid}),
    )
    .await
    .unwrap();
    let (url, server) = host_fixture(host.clone()).await;
    let binding = joined_route(url.clone(), &member());
    let (local, _ltmp, path) = center().await;
    local
        .cyfs_dispatch
        .write()
        .unwrap()
        .joined_groups
        .push(binding.clone());
    let msg = message(&member(), Some(sid), "signed payload", u64::MAX - 100);
    let jwt = msg.to_jwt(&key(&member()), &member().to_string()).unwrap();
    let route = local
        .cyfs_dispatch
        .read()
        .unwrap()
        .message_route(&msg, &group())
        .unwrap()
        .unwrap();
    assert!(route.target.contains("/sessions/"));
    assert!(!route.target.contains("项目"));
    let result = crate::cyfs_dispatch::send(None, &route, &msg, Some(&jwt), &msg.gen_obj_id().0)
        .await
        .unwrap();
    assert!(result.ok, "{result:?}");
    let saved = host
        .groups
        .object(&msg.gen_obj_id().0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.2.as_deref(), Some(jwt.as_str()));
    let replay = crate::cyfs_dispatch::send(None, &route, &msg, Some(&jwt), &msg.gen_obj_id().0)
        .await
        .unwrap();
    assert!(replay.ok);
    let second = send(&host, &owner(), Some(sid), "older sender timestamp", 1).await;
    local.sync_joined_group(&binding).await.unwrap();
    let key = session_key(&group(), Some(sid)).unwrap();
    let mailbox = MailboxAddress::new(member(), Some(key.clone())).unwrap();
    let records = local
        .msg_box_db
        .list_records(&mailbox, &MailboxKind::Inbox, None, false)
        .await
        .unwrap();
    assert!(
        records.iter().all(|r| r.msg_id != msg.gen_obj_id().0),
        "the member's own message is not projected into their INBOX"
    );
    let after = records
        .iter()
        .find(|r| r.msg_id == second.gen_obj_id().0)
        .unwrap();
    let meta = host.groups.load(&group()).await.unwrap().unwrap().messages
        [&second.gen_obj_id().0.to_string()]
        .clone();
    assert_eq!(after.sort_key, meta.accepted_at_ms);
    assert_ne!(after.sort_key, second.created_at_ms);
    assert_eq!(
        local
            .groups
            .object(&msg.gen_obj_id().0)
            .await
            .unwrap()
            .unwrap()
            .2,
        Some(jwt)
    );
    local
        .handle_update_record_state(
            after.record_id.clone(),
            buckyos_api::RecipientState::Read,
            context(&member()),
        )
        .await
        .unwrap();
    local.sync_joined_group(&binding).await.unwrap();
    let state = host.groups.load(&group()).await.unwrap().unwrap();
    assert_eq!(
        state.read_markers[sid][&member().to_string()],
        state.messages[&second.gen_obj_id().0.to_string()].session_seq
    );
    let count = records.len();
    drop(local);
    let reopened = opened(&path).await;
    reopened.sync_joined_group(&binding).await.unwrap();
    assert_eq!(
        reopened
            .msg_box_db
            .list_records(&mailbox, &MailboxKind::Inbox, None, false)
            .await
            .unwrap()
            .len(),
        count
    );
    assert!(reopened.joined_groups(&member()).await.unwrap()[0]
        .doc_cache
        .is_some());
    server.abort();
}

#[tokio::test]
async fn joined_sync_erases_redacted_bodies_and_stops_after_removal_or_group_deletion() {
    let (host, _htmp, _) = center().await;
    create(&host, json!({})).await;
    join(&host, &member()).await;
    let original = send(&host, &owner(), None, "secret", 1).await;
    // A pre-push host also kept the plaintext in a message change's action.
    let mut legacy = host.groups.begin(&group()).await.unwrap();
    legacy.state.changes.last_mut().unwrap().data["action"] = json!("secret");
    legacy.commit().await.unwrap();
    let (url, server) = host_fixture(host.clone()).await;
    let member_route = joined_route(url.clone(), &member());
    let owner_route = joined_route(url, &owner());
    let (local, _ltmp, path) = center().await;
    local.sync_joined_group(&member_route).await.unwrap();
    local.sync_joined_group(&owner_route).await.unwrap();
    let mut redact = message(&owner(), None, "", 2);
    redact.relates_to = Some(MsgRelation {
        rel: MsgRelType::Redact,
        target: original.gen_obj_id().0,
        key: None,
    });
    assert!(
        host.accept_group_message(&actor(owner()), redact, None)
            .await
            .unwrap()
            .ok
    );
    let page = host.group_changes(&actor(member()), &group(), None, 100).await.unwrap();
    let original_change = page["items"].as_array().unwrap().iter()
        .find(|c| c["message"]["obj_id"] == json!(original.gen_obj_id().0)).unwrap();
    assert!(original_change["message"]["redacted"] == true && original_change["action"].is_null());
    local.sync_joined_group(&member_route).await.unwrap();
    assert!(local
        .groups
        .object(&original.gen_obj_id().0)
        .await
        .unwrap()
        .unwrap()
        .1
        .is_none());
    let mailbox = MailboxAddress::new(member(), Some(group().to_string())).unwrap();
    let original_record = local
        .msg_box_db
        .list_records(&mailbox, &MailboxKind::Inbox, None, false)
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.msg_id == original.gen_obj_id().0)
        .unwrap();
    assert!(local
        .build_record_view(original_record, Some(true))
        .await
        .unwrap()
        .msg
        .is_none());
    call(
        &host,
        &owner(),
        "group.remove_member",
        json!({"member_did":member()}),
    )
    .await
    .unwrap();
    assert_eq!(
        local.sync_joined_group(&member_route).await.unwrap()["stopped"],
        true
    );
    assert_eq!(
        local.sync_joined_group(&owner_route).await.unwrap()["stopped"],
        false
    );
    call(
        &host,
        &owner(),
        "group.delete",
        json!({"idempotency_key":"delete"}),
    )
    .await
    .unwrap();
    assert_eq!(
        local.sync_joined_group(&owner_route).await.unwrap()["stopped"],
        true
    );
    let tombstone = host.groups.load(&group()).await.unwrap().unwrap();
    assert!(tombstone.members.is_empty());
    assert!(tombstone.tombstone_readers.contains(&member().to_string()));
    assert_eq!(tombstone.changes.len(), 1);
    let notice = host
        .group_changes(&actor(member()), &group(), None, 10)
        .await
        .unwrap();
    assert!(notice["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["action"] == "entity.group_deleted"));
    assert!(host
        .group_changes(&actor(agent()), &group(), None, 10)
        .await
        .is_err());
    drop(local);
    let local = opened(&path).await;
    assert!(local.joined_groups(&owner()).await.unwrap()[0].stopped);
    assert!(local.joined_groups(&member()).await.unwrap()[0].stopped);
    server.abort();
}

#[tokio::test]
async fn guest_requests_are_atomic_idempotent_and_do_not_leak_other_sessions() {
    let (c, _tmp, _) = center().await;
    create(&c, json!({"membership":{"guest_entry":{"session_template":"tickets","max_open_per_guest":1,"auth_methods":{"password":true}}},"session_templates":{"tickets":{"membership":{"roles":["owner","admin"]},"rules":{"allow_guests":true}}}})).await;
    accept_visitor_share(&c, &guest()).await;
    let p = json!({"request_id":"request1"});
    let one = call(&c, &guest(), "group.submit_guest_request", p.clone())
        .await
        .unwrap();
    let two = call(&c, &guest(), "group.submit_guest_request", p)
        .await
        .unwrap();
    assert_eq!(one, two);
    assert_eq!(
        c.groups
            .load(&group())
            .await
            .unwrap()
            .unwrap()
            .sessions
            .len(),
        1
    );
    assert!(call(
        &c,
        &guest(),
        "group.submit_guest_request",
        json!({"request_id":"request2"})
    )
    .await
    .is_err());
    let sessions = c.group_sessions(&actor(guest()), &group()).await.unwrap();
    assert_eq!(sessions["items"].as_array().unwrap().len(), 1);
    assert!(sessions["group_doc"].is_null());
    assert_eq!(sessions["items"][0]["has_guests"], true);
    let sid = one["session_id"].as_str().unwrap();
    send(&c, &guest(), Some(sid), "ticket", 1).await;
    assert!(call(&c, &guest(), "group.list_members", json!({}))
        .await
        .is_err());
    let mut tx = c.groups.begin(&group()).await.unwrap();
    tx.state.configuration["access"] =
        json!({"allowed_clients":{"only":["staff"]},"allow_unverified_remote":false});
    tx.commit().await.unwrap();
    let remote = GroupActor {
        did: guest(),
        client: None,
        remote: true,
    };
    assert!(c.group_sessions(&remote, &group()).await.is_err());
}

#[tokio::test]
async fn post_hooks_cache_terminal_decisions_retry_unavailability_and_cannot_bypass_rate_limits() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let decision = Arc::new(std::sync::Mutex::new("deny".to_string()));
    let count = Arc::new(AtomicUsize::new(0));
    let secret = Arc::new(std::sync::Mutex::new(String::new()));
    let hook_decision = decision.clone();
    let hook_count = count.clone();
    let hook_secret = secret.clone();
    let (url, server) = http_fixture(move |req| {
        let decision = hook_decision.lock().unwrap().clone();
        let secret = hook_secret.lock().unwrap().clone();
        hook_count.fetch_add(1, Ordering::SeqCst);
        async move {
            assert!(req.headers().get("authorization").is_none());
            let timestamp = req.headers()[buckyos_api::GROUP_HOOK_TIMESTAMP_HEADER]
                .to_str()
                .unwrap()
                .to_string();
            let signature = req.headers()[buckyos_api::GROUP_HOOK_SIGNATURE_HEADER]
                .to_str()
                .unwrap()
                .to_string();
            let raw = req.into_body().collect().await.unwrap().to_bytes();
            let now = MessageCenter::now_ms() / 1000;
            if !buckyos_api::verify_group_hook_signature(&secret, &timestamp, &raw, &signature, now) {
                return Response::builder()
                    .status(StatusCode::UNAUTHORIZED)
                    .body(http_body("{}"))
                    .unwrap();
            }
            assert!(!buckyos_api::verify_group_hook_signature("other", &timestamp, &raw, &signature, now));
            assert!(!buckyos_api::verify_group_hook_signature(&secret, &timestamp, &raw, &signature, now + 301));
            let body: Value = serde_json::from_slice(&raw).unwrap();
            assert_eq!(body["operation"], "post");
            assert_eq!(body["group_did"], json!(group()));
            assert_eq!(body["group_host"], json!(DID::new("web", "test.example")));
            assert!(body["msg"].is_object());
            Response::builder()
                .status(if decision == "unavailable" {
                    StatusCode::SERVICE_UNAVAILABLE
                } else {
                    StatusCode::OK
                })
                .header("content-type", "application/json")
                .body(http_body(json!({"decision":decision}).to_string()))
                .unwrap()
        }
    })
    .await;
    let (c, _tmp, _) = center().await;
    let created = create(&c, json!({"default_session":{"hooks":[{"point":"post","service":url,"may_grant":true,"on_unavailable":"deny","timeout_ms":1000}]}})).await;
    assert_eq!(created["hook_secrets"][0]["scope"], "default_session");
    assert_eq!(created["hook_secrets"][0]["index"], 0);
    *secret.lock().unwrap() = created["hook_secrets"][0]["secret"]
        .as_str()
        .unwrap()
        .to_string();
    let config = call(&c, &owner(), "group.get_config", json!({}))
        .await
        .unwrap();
    assert!(config["default_session"]["hooks"][0].get("secret").is_none());
    assert_eq!(config["default_session"]["hooks"][0]["service"], json!(url));
    join(&c, &member()).await;
    let access = call(&c, &member(), "group.check_access", json!({"action":"session.post"}))
        .await
        .unwrap();
    assert_eq!(access["allowed"], "hook_dependent");
    let before = c.groups.load(&group()).await.unwrap().unwrap().group_seq;
    let denied = message(&member(), None, "denied", 1);
    let one = c
        .accept_group_message(&actor(member()), denied.clone(), None)
        .await
        .unwrap();
    assert!(!one.ok && one.reason.as_deref() == Some("hook-denied"));
    let two = c
        .accept_group_message(&actor(member()), denied, None)
        .await
        .unwrap();
    assert_eq!(one, two);
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert_eq!(
        c.groups.load(&group()).await.unwrap().unwrap().group_seq,
        before
    );
    *decision.lock().unwrap() = "unavailable".into();
    let retry = message(&member(), None, "retry", 2);
    assert!(c
        .accept_group_message(&actor(member()), retry.clone(), None)
        .await
        .is_err());
    assert!(!c
        .groups
        .load(&group())
        .await
        .unwrap()
        .unwrap()
        .operations
        .contains_key(&format!("message:{}", retry.gen_obj_id().0.to_string())));
    *decision.lock().unwrap() = "allow".into();
    assert!(
        c.accept_group_message(&actor(member()), retry, None)
            .await
            .unwrap()
            .ok
    );
    assert_eq!(count.load(Ordering::SeqCst), 3);
    let rotated = call(&c, &owner(), "group.rotate_hook_secret", json!({"index":0}))
        .await
        .unwrap();
    let new_secret = rotated["secret"].as_str().unwrap().to_string();
    assert_ne!(new_secret, *secret.lock().unwrap());
    assert_ne!(rotated["revision"], created["revision"]);
    assert!(call(&c, &owner(), "group.rotate_hook_secret", json!({"index":1}))
        .await
        .is_err());
    assert!(call(&c, &member(), "group.rotate_hook_secret", json!({"index":0}))
        .await
        .is_err());
    let stale = message(&member(), None, "stale secret", 20);
    assert!(c
        .accept_group_message(&actor(member()), stale, None)
        .await
        .is_err());
    *secret.lock().unwrap() = new_secret.clone();
    assert!(
        c.accept_group_message(&actor(member()), message(&member(), None, "rotated", 21), None)
            .await
            .unwrap()
            .ok
    );
    let events = call(&c, &owner(), "group.list_events", json!({}))
        .await
        .unwrap();
    assert!(!events.to_string().contains(&new_secret));
    let sessions = c.group_sessions(&actor(owner()), &group()).await.unwrap();
    assert!(!sessions.to_string().contains(&new_secret));
    assert!(sessions["items"][0]["rules"]["hooks"][0].get("secret").is_none());
    let mut tx = c.groups.begin(&group()).await.unwrap();
    tx.state.configuration["default_session"]["post"] = json!("nobody");
    tx.state.configuration["default_session"]["hooks"][0]["on_unavailable"] = json!("native_only");
    tx.commit().await.unwrap();
    assert!(
        c.accept_group_message(&actor(member()), message(&member(), None, "grant", 3), None)
            .await
            .unwrap()
            .ok
    );
    *decision.lock().unwrap() = "unavailable".into();
    assert!(
        !c.accept_group_message(
            &actor(member()),
            message(&member(), None, "dynamic permission lost", 4),
            None
        )
        .await
        .unwrap()
        .ok
    );
    let mut tx = c.groups.begin(&group()).await.unwrap();
    tx.state.configuration["default_session"]["post"] = json!("all_participants");
    tx.state.configuration["limits"]["messages_per_window"] = json!(1);
    tx.state.rates.clear();
    tx.commit().await.unwrap();
    assert!(
        c.accept_group_message(
            &actor(member()),
            message(&member(), None, "native fallback", 5),
            None
        )
        .await
        .unwrap()
        .ok
    );
    let calls = count.load(Ordering::SeqCst);
    assert!(c
        .accept_group_message(
            &actor(member()),
            message(&member(), None, "rate limited", 6),
            None
        )
        .await
        .is_err());
    assert_eq!(count.load(Ordering::SeqCst), calls);
    server.abort();
}

#[tokio::test]
async fn attachments_require_the_exact_message_context_and_remote_client_policy() {
    let (c, _tmp, _) = center().await;
    create(&c, json!({})).await;
    join(&c, &member()).await;
    call(
        &c,
        &owner(),
        "group.create_session",
        json!({"session_id":"files"}),
    )
    .await
    .unwrap();
    let attachment = ndn_lib::build_named_object_by_json("file", &json!({"name":"file.txt"})).0;
    let unrelated = ndn_lib::build_named_object_by_json("file", &json!({"name":"other.txt"})).0;
    let mut msg = message(&owner(), Some("files"), "attachment", 1);
    msg.content.refs.push(ndn_lib::RefItem {
        role: ndn_lib::RefRole::Output,
        target: ndn_lib::RefTarget::DataObj {
            obj_id: attachment.clone(),
            uri_hint: None,
        },
        label: None,
    });
    assert!(
        c.accept_group_message(&actor(owner()), msg.clone(), None)
            .await
            .unwrap()
            .ok
    );
    let context_path = format!(
        "{}/{}",
        session_key(&group(), Some("files")).unwrap(),
        msg.gen_obj_id().0.to_string()
    );
    c.authorize_group_attachment(&actor(member()), &attachment, &context_path)
        .await
        .unwrap();
    assert!(c
        .authorize_group_attachment(&actor(guest()), &attachment, &context_path)
        .await
        .is_err());
    assert!(c
        .authorize_group_attachment(&actor(member()), &unrelated, &context_path)
        .await
        .is_err());
    assert!(c
        .authorize_group_attachment(
            &actor(member()),
            &attachment,
            &format!("{}/{}", group().to_string(), msg.gen_obj_id().0.to_string())
        )
        .await
        .is_err());
    let mut tx = c.groups.begin(&group()).await.unwrap();
    tx.state.configuration["access"] =
        json!({"allowed_clients":{"only":["messagehub"]},"allow_unverified_remote":false});
    tx.commit().await.unwrap();
    let remote = GroupActor {
        did: member(),
        client: None,
        remote: true,
    };
    assert!(c
        .authorize_group_attachment(&remote, &attachment, &context_path)
        .await
        .is_err());
    c.authorize_group_attachment(&actor(member()), &attachment, &context_path)
        .await
        .unwrap();
    let mut redact = message(&owner(), Some("files"), "", 2);
    redact.relates_to = Some(MsgRelation {
        rel: MsgRelType::Redact,
        target: msg.gen_obj_id().0,
        key: None,
    });
    assert!(
        c.accept_group_message(&actor(owner()), redact, None)
            .await
            .unwrap()
            .ok
    );
    assert!(c
        .authorize_group_attachment(&actor(member()), &attachment, &context_path)
        .await
        .is_err());
}

#[tokio::test]
async fn deleted_guest_sessions_keep_minimal_notifications_and_existing_local_copies() {
    let (host, _htmp, _) = center().await;
    create(&host, json!({"membership":{"guest_entry":{"session_template":"tickets","max_open_per_guest":1,"auth_methods":{"password":true}}},"session_templates":{"tickets":{"membership":{"roles":["owner"]},"rules":{"allow_guests":true}}}})).await;
    accept_visitor_share(&host, &guest()).await;
    let session = call(
        &host,
        &guest(),
        "group.submit_guest_request",
        json!({"request_id":"ticket"}),
    )
    .await
    .unwrap();
    let sid = session["session_id"].as_str().unwrap();
    let msg = send(&host, &guest(), Some(sid), "my ticket", 1).await;
    let state = host.groups.load(&group()).await.unwrap().unwrap();
    let (url, server) = host_fixture(host.clone()).await;
    let route = joined_route(url, &guest());
    let (local, _tmp, _) = center().await;
    local.sync_joined_group(&route).await.unwrap();
    call(
        &host,
        &owner(),
        "group.delete_session",
        json!({"session_id":sid,"expected_revision":state.sessions[sid].revision}),
    )
    .await
    .unwrap();
    local.sync_joined_group(&route).await.unwrap();
    let cached = local.joined_groups(&guest()).await.unwrap();
    assert!(cached[0].session_cache.is_empty());
    assert!(cached[0].stopped);
    assert!(local
        .groups
        .object(&msg.gen_obj_id().0)
        .await
        .unwrap()
        .unwrap()
        .1
        .is_some());
    let changes = host
        .group_changes(&actor(guest()), &group(), None, 100)
        .await
        .unwrap();
    assert!(changes["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["action"] == "session.deleted"));
    assert!(host
        .authorize_group_message(&actor(guest()), &msg.gen_obj_id().0)
        .await
        .is_err());
    server.abort();
}

#[tokio::test]
async fn generic_message_rpcs_cannot_bypass_group_actor_authentication() {
    let (c, _tmp, _) = center().await;
    create(&c, json!({})).await;
    join(&c, &member()).await;
    let msg = message(&member(), None, "authenticated", 1);
    assert!(c
        .handle_dispatch(msg.clone(), None, None, RPCContext::default())
        .await
        .is_err());
    assert!(c
        .handle_post_send(msg.clone(), None, RPCContext::default())
        .await
        .is_err());
    assert!(c
        .handle_dispatch(msg.clone(), None, None, context(&guest()))
        .await
        .is_err());
    assert!(c
        .handle_post_send(msg.clone(), None, context(&guest()))
        .await
        .is_err());
    assert!(
        c.handle_post_send(msg.clone(), None, context(&member()))
            .await
            .unwrap()
            .ok
    );
    assert!(c
        .handle_get_message(msg.gen_obj_id().0, RPCContext::default())
        .await
        .is_err());
    let mailbox = MailboxAddress::new(group(), None).unwrap();
    assert!(c
        .handle_list_box_by_time(
            mailbox.clone(),
            MailboxKind::GroupInbox,
            None,
            None,
            None,
            None,
            None,
            Some(true),
            context(&guest())
        )
        .await
        .is_err());
    assert!(!c
        .handle_list_box_by_time(
            mailbox,
            MailboxKind::GroupInbox,
            None,
            None,
            None,
            None,
            None,
            Some(true),
            context(&member())
        )
        .await
        .unwrap()
        .items
        .is_empty());
}

#[tokio::test]
async fn shadow_members_require_registered_tunnel_consent_and_authenticated_transport() {
    let (c, _tmp, _) = center().await;
    c.register_tunnel("test-tunnel".into(), owner(), "telegram".into())
        .unwrap();
    create(&c, json!({})).await;
    let shadow = DID::new("msgtunnel", "123.user.test-tunnel");
    let invite = call(
        &c,
        &owner(),
        "group.invite_member",
        json!({"member_did":shadow}),
    )
    .await
    .unwrap();
    assert_eq!(invite["state"], "invited");
    let accept = json!({"invitation_id":invite["invite_id"],"idempotency_key":"shadow-join","attestation":{"member_did":shadow,"source_event":{"event_id":"platform-event","user_consent":true}}});
    assert!(
        call(&c, &member(), "group.accept_invitation", accept.clone())
            .await
            .is_err()
    );
    let mut no_consent = accept.clone();
    no_consent["attestation"]["source_event"]["user_consent"] = json!(false);
    assert!(call(&c, &owner(), "group.accept_invitation", no_consent)
        .await
        .is_err());
    let mut forged = accept.clone();
    forged["attestation"]["member_did"] = json!(member());
    assert!(call(&c, &owner(), "group.accept_invitation", forged)
        .await
        .is_err());
    let first = call(&c, &owner(), "group.accept_invitation", accept.clone())
        .await
        .unwrap();
    let second = call(&c, &owner(), "group.accept_invitation", accept)
        .await
        .unwrap();
    assert_eq!(first, second);
    assert_eq!(first["state"], "active");
    assert_eq!(first["entity_kind"], "user");
    let state = c.groups.load(&group()).await.unwrap().unwrap();
    assert!(state
        .audit
        .iter()
        .any(|a| a["action"] == "tunnel-attestation" && a["member"] == json!(shadow)));
    let msg = message(&shadow, None, "external consented sender", 1);
    assert!(c
        .handle_dispatch(msg.clone(), None, None, context(&member()))
        .await
        .is_err());
    assert!(
        c.handle_dispatch(msg.clone(), None, None, context(&owner()))
            .await
            .unwrap()
            .ok
    );
    let mut remote_request = Request::builder()
        .method("GET")
        .uri(format!("/{}/inbox", group().to_string()))
        .header("host", "test.example")
        .header(
            "authorization",
            format!("Bearer {}", context(&shadow).token.unwrap()),
        )
        .body(http_body(""))
        .unwrap();
    assert_eq!(
        crate::group_http::serve(&c, &mut remote_request)
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn group_did_publication_is_atomic_retryable_and_survives_restart() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let available = Arc::new(AtomicBool::new(false));
    let attempts = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let success = available.clone();
    let requests = attempts.clone();
    let (url, server) = http_fixture(move |req| {
        let available = success.load(Ordering::SeqCst);
        let requests = requests.clone();
        async move {
            let request: Value =
                serde_json::from_slice(&req.into_body().collect().await.unwrap().to_bytes())
                    .unwrap();
            assert_eq!(request["method"], "sys_config_exec_tx");
            requests.lock().unwrap().push(request.clone());
            Response::builder()
                .status(if available {
                    StatusCode::OK
                } else {
                    StatusCode::SERVICE_UNAVAILABLE
                })
                .header("content-type", "application/json")
                .body(http_body(
                    json!({"sys":[request["sys"][0]],"result":0}).to_string(),
                ))
                .unwrap()
        }
    })
    .await;
    let client =
        buckyos_api::SystemConfigClient::new(Some(&url), context(&owner()).token.as_deref());
    let (c, _tmp, path) = center().await;
    create(&c, json!({})).await;
    assert!(c.publish_group_documents_with(&client).await.is_err());
    assert!(attempts.lock().unwrap().is_empty(), "nothing is published unsigned");
    let zone = &crate::test_cross_zone::ZONE_A;
    c.zone_signer.set(zone.signer());
    assert!(c.publish_group_documents_with(&client).await.is_err());
    let base = format!("resolver/cache/{}/did", group().to_string());
    let first = attempts.lock().unwrap()[0].clone();
    let actions = &first["params"]["actions"];
    assert_eq!(actions[format!("{base}/state")]["action"], "update");
    let state: Value =
        serde_json::from_str(actions[format!("{base}/state")]["value"].as_str().unwrap()).unwrap();
    assert_eq!(state["doc_type"], "group");
    let jwt = actions[format!("{base}/doc")]["value"].as_str().unwrap();
    let header = jsonwebtoken::decode_header(jwt).unwrap();
    assert_eq!(header.kid, Some(format!("{}#main_key", zone.device().to_string())));
    let published = name_lib::decode_json_from_jwt_with_pk(
        jwt,
        &jsonwebtoken::DecodingKey::from_ed_components(zone.x).unwrap(),
    )
    .unwrap();
    assert_eq!(published["entity_type"], "group");
    assert_eq!(published["controller"], json!(owner()));
    let iat = published["iat"].as_u64().unwrap();
    assert!(iat > 0);
    assert_eq!(state["document_version"], json!(iat));
    assert!(published["exp"].as_u64().unwrap() > iat);
    drop(c);
    let c = opened(&path).await;
    c.zone_signer.set(zone.signer());
    available.store(true, Ordering::SeqCst);
    c.publish_group_documents_with(&client).await.unwrap();
    c.publish_group_documents_with(&client).await.unwrap();
    assert_eq!(attempts.lock().unwrap().len(), 2);
    send(&c, &owner(), None, "does not republish Doc", 1).await;
    c.publish_group_documents_with(&client).await.unwrap();
    assert_eq!(attempts.lock().unwrap().len(), 2);
    call(
        &c,
        &owner(),
        "group.delete",
        json!({"idempotency_key":"delete"}),
    )
    .await
    .unwrap();
    c.publish_group_documents_with(&client).await.unwrap();
    let requests = attempts.lock().unwrap();
    assert_eq!(requests.len(), 3);
    let actions = &requests[2]["params"]["actions"];
    let state: Value =
        serde_json::from_str(actions[format!("{base}/state")]["value"].as_str().unwrap()).unwrap();
    assert_eq!(state["document_status"], "tombstoned");
    assert_eq!(actions[format!("{base}/doc")]["action"], "remove");
    server.abort();
}

#[test]
fn delegated_signatures_are_bound_to_the_author_document_and_authorized_key() {
    let author = DID::new("web", "author.test.example");
    let signer = member();
    let kid = format!("{}#allowed", signer.to_string());
    let doc = json!({"id":author,"authentication":[kid]});
    assert!(buckyos_api::lists_signer(&doc, &signer, &kid));
    assert!(!buckyos_api::lists_signer(
        &doc,
        &signer,
        &format!("{}#other", signer.to_string())
    ));
    let embedded = json!({"id":author,"authentication":[{"id":kid}]});
    assert!(buckyos_api::lists_signer(&embedded, &signer, &kid));
    let msg = message(&author, None, "delegated", 1);
    let jwt = msg.to_jwt(&key(&signer), &kid).unwrap();
    let verified =
        ndn_lib::verify_msg_object_jwt(&jwt, &DecodingKey::from_ed_components(&signer.id).unwrap())
            .unwrap();
    assert_eq!(verified.msg, msg);
    assert_eq!(verified.kid, kid);
}

#[tokio::test]
async fn invitation_expiration_is_persisted_once_and_can_be_reinvited() {
    let (c, _tmp, path) = center().await;
    create(&c, json!({})).await;
    let invite = call(
        &c,
        &owner(),
        "group.invite_member",
        json!({"member_did":member()}),
    )
    .await
    .unwrap();
    let mut tx = c.groups.begin(&group()).await.unwrap();
    tx.state
        .members
        .get_mut(&member().to_string())
        .unwrap()
        .expires_at_ms = Some(MessageCenter::now_ms() - 1);
    tx.commit().await.unwrap();
    call(&c, &owner(), "group.list_members", json!({}))
        .await
        .unwrap();
    let expired = c.groups.load(&group()).await.unwrap().unwrap();
    assert_eq!(
        expired.members[&member().to_string()].state,
        MemberStatus::Expired
    );
    c.expire_group_invitations(&group()).await.unwrap();
    assert_eq!(
        c.groups.load(&group()).await.unwrap().unwrap().group_seq,
        expired.group_seq
    );
    assert!(call(
        &c,
        &member(),
        "group.accept_invitation",
        json!({"invitation_id":invite["invite_id"]})
    )
    .await
    .is_err());
    drop(c);
    let c = opened(&path).await;
    assert_eq!(
        c.groups.load(&group()).await.unwrap().unwrap().members[&member().to_string()].state,
        MemberStatus::Expired
    );
    join(&c, &member()).await;
    assert_eq!(
        c.groups.load(&group()).await.unwrap().unwrap().members[&member().to_string()].epoch,
        1
    );
}

#[tokio::test]
async fn message_hub_group_ui_contract() {
    let (c, _tmp, _) = center().await;
    let created = call(&c,&owner(),"group.create",json!({"idempotency_key":"ui","profile":{"name":"Launch crew"},"invitations":[{"member_did":member()}]})).await.unwrap();
    assert_eq!(created["group_did"], json!(group()));
    let mine = c
        .group_rpc("group.list_by_member", json!({}), context(&owner()))
        .await
        .unwrap();
    assert_eq!(mine["items"][0]["doc"]["id"], json!(group()));
    assert_eq!(mine["items"][0]["doc"]["profile"]["name"], "Launch crew");
    assert_eq!(mine["items"][0]["doc"]["owner"], json!(owner()));
    assert_eq!(mine["items"][0]["member"]["role"], "owner");
    assert_eq!(mine["items"][0]["member"]["state"], "active");
    let invited = c
        .group_rpc("group.list_by_member", json!({}), context(&member()))
        .await
        .unwrap();
    assert_eq!(invited["items"].as_array().unwrap().len(), 0);
    assert_eq!(invited["invitations"][0]["doc"]["id"], json!(group()));
    assert_eq!(invited["invitations"][0]["member"]["state"], "invited");
    assert!(invited["invitations"][0]["member"]["invitation_id"].is_string());
    let sessions = serde_json::to_value(
        c.list_sessions_scoped(owner(), Some(50), None, None, Some(true), None, None)
            .await
            .unwrap(),
    )
    .unwrap();
    let main = sessions["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["session_id"] == json!(group().to_string()))
        .unwrap();
    assert_eq!(main["state"]["origin"], "group");
    assert_eq!(main["state"]["registered"], true);
    assert_eq!(main["state"]["peer_did"], json!(group()));

    let member_sessions = serde_json::to_value(
        c.list_sessions_scoped(member(), Some(50), None, None, Some(true), None, None)
            .await
            .unwrap(),
    )
    .unwrap();
    let notice = member_sessions["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| {
            s["last_record"]["msg"]["content"]["machine"]["intent"] == "buckyos.group_invitation"
        })
        .unwrap();
    assert_eq!(
        notice["session_id"],
        json!(format!("dm:{}", owner().to_string()))
    );
    let invite = &notice["last_record"]["msg"];
    assert_eq!(invite["from"], json!(owner()));
    assert_eq!(invite["content"]["machine"]["data"]["action"], "invite");
    assert_eq!(
        invite["content"]["machine"]["data"]["group_did"],
        json!(group())
    );
    assert_eq!(
        invite["content"]["machine"]["data"]["data"]["state"],
        "invited"
    );
    let invite_id = invite["content"]["machine"]["data"]["data"]["invite_id"]
        .as_str()
        .unwrap()
        .to_string();
    let access = call(
        &c,
        &member(),
        "group.check_access",
        json!({"action":"session.post"}),
    )
    .await
    .unwrap();
    assert_eq!(access["allowed"], false);
    assert!(call(
        &c,
        &member(),
        "group.accept_invitation",
        json!({"invitation_id":"stale"})
    )
    .await
    .is_err());
    call(
        &c,
        &member(),
        "group.accept_invitation",
        json!({"invitation_id":invite_id}),
    )
    .await
    .unwrap();
    let access = call(
        &c,
        &member(),
        "group.check_access",
        json!({"action":"session.post"}),
    )
    .await
    .unwrap();
    assert_eq!(access["allowed"], true);
    let members = call(&c, &owner(), "group.list_members", json!({}))
        .await
        .unwrap();
    assert_eq!(members["items"].as_array().unwrap().len(), 2);

    let topic = call(
        &c,
        &owner(),
        "group.create_session",
        json!({"title":"Design","idempotency_key":"s1"}),
    )
    .await
    .unwrap();
    let key = topic["session"].as_str().unwrap().to_string();
    assert!(key.starts_with(&format!("{}/", group().to_string())));
    let listed = call(&c, &member(), "group.list_sessions", json!({}))
        .await
        .unwrap();
    assert!(listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["session"] == json!(key) && s["shared_state"]["title"] == "Design"));

    send(&c, &owner(), None, "hello", 1).await;
    let timeline = serde_json::to_value(
        c.list_session_scoped(
            owner(),
            group().to_string(),
            Some(50),
            None,
            None,
            Some(true),
            Some(true),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    let own: Vec<_> = timeline["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["msg"]["content"]["content"] == "hello")
        .map(|i| {
            (
                i["direction"].as_str().unwrap().to_string(),
                i["from"].clone(),
            )
        })
        .collect();
    assert!(
        own.contains(&("out".to_string(), json!(owner()))),
        "{own:?}"
    );
    assert!(
        !own.contains(&("in".to_string(), json!(owner()))),
        "the sender's own message is not projected into their INBOX: {own:?}"
    );
}

#[tokio::test]
async fn friends_join_automatically_strangers_confirm_and_blocked_inviters_are_ignored() {
    let (c, _tmp, _) = center().await;
    create(&c, json!({})).await;
    c.contact_mgr
        .update_contact(
            owner(),
            ContactPatch {
                access_level: Some(AccessGroupLevel::Allow),
                ..Default::default()
            },
            Some(member()),
        )
        .await
        .unwrap();
    let friend = call(
        &c,
        &owner(),
        "group.invite_member",
        json!({"member_did":member()}),
    )
    .await
    .unwrap();
    assert_eq!(friend["state"], "active");
    let state = c.groups.load(&group()).await.unwrap().unwrap();
    assert_eq!(state.role(&member()), Some(GroupRole::Member));
    assert_eq!(state.members[&member().to_string()].epoch, 1);
    let inbox = notices(&c, &member(), &owner(), MailboxKind::Inbox).await;
    assert!(inbox
        .iter()
        .any(|n| n["action"] == "invite" && n["data"]["state"] == "active"));
    assert_eq!(
        call(
            &c,
            &member(),
            "group.accept_invitation",
            json!({"invitation_id":friend["invite_id"]})
        )
        .await
        .unwrap()["state"],
        "active"
    );

    let stranger = call(
        &c,
        &owner(),
        "group.invite_member",
        json!({"member_did":guest()}),
    )
    .await
    .unwrap();
    assert_eq!(stranger["state"], "invited");
    assert!(notices(&c, &guest(), &owner(), MailboxKind::Inbox)
        .await
        .is_empty());
    let request_box = notices(&c, &guest(), &owner(), MailboxKind::RequestBox).await;
    assert!(request_box
        .iter()
        .any(|n| n["action"] == "invite" && n["data"]["state"] == "invited"));
    assert!(call(
        &c,
        &guest(),
        "group.accept_invitation",
        json!({"invitation_id":"another"})
    )
    .await
    .is_err());
    let joined = call(
        &c,
        &guest(),
        "group.accept_invitation",
        json!({"invitation_id":stranger["invite_id"]}),
    )
    .await
    .unwrap();
    assert_eq!(joined["state"], "active");
    call(
        &c,
        &owner(),
        "group.remove_member",
        json!({"member_did":guest()}),
    )
    .await
    .unwrap();

    c.contact_mgr
        .block_contact(owner(), None, Some(guest()))
        .await
        .unwrap();
    let blocked = call(
        &c,
        &owner(),
        "group.invite_member",
        json!({"member_did":guest()}),
    )
    .await
    .unwrap();
    assert_eq!(blocked["state"], "invited");
    let invites = |items: &[Value]| items.iter().filter(|n| n["action"] == "invite").count();
    assert_eq!(
        invites(&notices(&c, &guest(), &owner(), MailboxKind::RequestBox).await),
        invites(&request_box)
    );
    assert_eq!(
        c.groups.load(&group()).await.unwrap().unwrap().members[&guest().to_string()].state,
        MemberStatus::Invited
    );
}

#[tokio::test]
async fn member_issued_invitations_need_approval_and_owners_appoint_admins_directly() {
    let (c, _tmp, _) = center().await;
    let created = create(&c, json!({})).await;
    call(&c,&owner(),"group.apply_config",json!({"expected_revision":created["revision"],"idempotency_key":"members-invite","patch":{"roles":{"member":["session.post","session.read","group.invite_member"]}}})).await.unwrap();
    join(&c, &member()).await;
    let invite = call(
        &c,
        &member(),
        "group.invite_member",
        json!({"member_did":guest()}),
    )
    .await
    .unwrap();
    assert_eq!(invite["state"], "invited");
    let accepted = call(
        &c,
        &guest(),
        "group.accept_invitation",
        json!({"invitation_id":invite["invite_id"],"idempotency_key":"pending-accept"}),
    )
    .await
    .unwrap();
    assert_eq!(accepted["state"], "pending_admin_approval");
    assert_eq!(accepted["invited_by"], json!(member()));
    let pending_seq = c.groups.load(&group()).await.unwrap().unwrap().group_seq;
    assert_eq!(
        call(
            &c,
            &guest(),
            "group.accept_invitation",
            json!({"invitation_id":invite["invite_id"],"idempotency_key":"pending-accept"}),
        )
        .await
        .unwrap(),
        accepted
    );
    assert_eq!(
        c.groups.load(&group()).await.unwrap().unwrap().group_seq,
        pending_seq
    );
    let pending = group_notices(&c, &owner()).await;
    assert!(pending.iter().any(|n| n["action"] == "pending_approval"
        && n["by"] == json!(guest())
        && n["data"]["member_did"] == json!(guest())
        && n["data"]["invited_by"] == json!(member())));
    assert!(call(
        &c,
        &member(),
        "group.approve_member",
        json!({"member_did":guest()})
    )
    .await
    .is_err());
    let approved = call(
        &c,
        &owner(),
        "group.approve_member",
        json!({"member_did":guest()}),
    )
    .await
    .unwrap();
    assert_eq!(approved["state"], "active");
    assert_eq!(approved["role"], "member");
    assert_eq!(
        call(
            &c,
            &guest(),
            "group.accept_invitation",
            json!({"invitation_id":invite["invite_id"],"idempotency_key":"pending-accept"}),
        )
        .await
        .unwrap(),
        approved
    );
    assert!(call(
        &c,
        &member(),
        "group.update_member_role",
        json!({"member_did":guest(),"role":"admin"})
    )
    .await
    .is_err());
    let promoted = call(
        &c,
        &owner(),
        "group.update_member_role",
        json!({"member_did":guest(),"role":"admin"}),
    )
    .await
    .unwrap();
    assert_eq!(promoted["role"], "admin");
    let state = c.groups.load(&group()).await.unwrap().unwrap();
    assert_eq!(state.role(&guest()), Some(GroupRole::Admin));
    assert!(state.capability(&guest(), "group.approve_member"));
}

#[tokio::test]
async fn agents_accept_only_their_owners_invitations_and_others_need_the_owner() {
    let (c, _tmp, _) = center().await;
    let created = create(&c, json!({})).await;
    let by_owner = call(
        &c,
        &owner(),
        "group.invite_member",
        json!({"member_did":agent()}),
    )
    .await
    .unwrap();
    assert_eq!(by_owner["state"], "active");
    let state = c.groups.load(&group()).await.unwrap().unwrap();
    assert_eq!(state.members[&agent().to_string()].entity_kind, "agent");
    call(
        &c,
        &owner(),
        "group.remove_member",
        json!({"member_did":agent()}),
    )
    .await
    .unwrap();

    call(&c,&owner(),"group.apply_config",json!({"expected_revision":created["revision"],"idempotency_key":"members-invite","patch":{"roles":{"member":["session.post","session.read","group.invite_member"]}}})).await.unwrap();
    join(&c, &member()).await;
    let by_member = call(
        &c,
        &member(),
        "group.invite_member",
        json!({"member_did":agent()}),
    )
    .await
    .unwrap();
    assert_eq!(by_member["state"], "invited");
    let to_owner = notices(&c, &owner(), &member(), MailboxKind::RequestBox).await;
    assert!(to_owner.iter().any(|n| n["action"] == "invite"
        && n["data"]["member_did"] == json!(agent())
        && n["data"]["state"] == "invited"));
    assert!(notices(&c, &agent(), &member(), MailboxKind::RequestBox)
        .await
        .is_empty());
    let accept = json!({"invitation_id":by_member["invite_id"],"member_did":agent()});
    assert!(
        call(&c, &guest(), "group.accept_invitation", accept.clone())
            .await
            .is_err()
    );
    assert!(
        call(&c, &member(), "group.accept_invitation", accept.clone())
            .await
            .is_err()
    );
    let accepted = call(&c, &owner(), "group.accept_invitation", accept)
        .await
        .unwrap();
    assert_eq!(accepted["state"], "pending_admin_approval");
    call(
        &c,
        &owner(),
        "group.approve_member",
        json!({"member_did":agent()}),
    )
    .await
    .unwrap();
    let state = c.groups.load(&group()).await.unwrap().unwrap();
    assert_eq!(state.role(&agent()), Some(GroupRole::Member));
    assert_eq!(state.members[&agent().to_string()].epoch, 2);
}

#[tokio::test]
async fn agents_with_group_chat_disabled_refuse_every_invitation() {
    let (c, _tmp, _) = center().await;
    let created = create(&c, json!({})).await;
    let disabled = |result: Result<Value>| match result {
        Err(kRPC::RPCErrors::NoPermission(reason)) => reason == "agent_group_disabled",
        _ => false,
    };
    assert!(disabled(
        call(
            &c,
            &owner(),
            "group.invite_member",
            json!({"member_did":private_agent()}),
        )
        .await
    ));
    let state = c.groups.load(&group()).await.unwrap().unwrap();
    assert!(!state.members.contains_key(&private_agent().to_string()));

    call(&c,&owner(),"group.apply_config",json!({"expected_revision":created["revision"],"idempotency_key":"members-invite","patch":{"roles":{"member":["session.post","session.read","group.invite_member"]}}})).await.unwrap();
    join(&c, &member()).await;
    assert!(disabled(
        call(
            &c,
            &member(),
            "group.invite_member",
            json!({"member_did":private_agent()}),
        )
        .await
    ));

    c.set_token_verifier(verifier(true));
    let pending = call(
        &c,
        &member(),
        "group.invite_member",
        json!({"member_did":private_agent()}),
    )
    .await
    .unwrap();
    assert_eq!(pending["state"], "invited");
    c.set_token_verifier(verifier(false));
    let accept = json!({"invitation_id":pending["invite_id"],"member_did":private_agent()});
    assert!(disabled(
        call(&c, &owner(), "group.accept_invitation", accept.clone()).await
    ));
    assert!(disabled(
        call(
            &c,
            &private_agent(),
            "group.accept_invitation",
            json!({"invitation_id":pending["invite_id"]}),
        )
        .await
    ));
    let result = call(&c, &member(), "group.accept_invitation", accept).await;
    assert!(
        matches!(result, Err(kRPC::RPCErrors::NoPermission(reason)) if reason == "agent-owner-required")
    );
    let state = c.groups.load(&group()).await.unwrap().unwrap();
    assert_eq!(
        state.members[&private_agent().to_string()].state,
        MemberStatus::Invited
    );
}

fn owner_not_member(result: Result<Value>) -> bool {
    matches!(result, Err(kRPC::RPCErrors::NoPermission(reason)) if reason == "agent_owner_not_member")
}

/// `member()` hosts an open group that `owner()` is not in yet.
async fn create_by_member(c: &MessageCenter) {
    call(
        c,
        &member(),
        "group.create",
        json!({"idempotency_key":"create","configuration":{"membership":{"join_policy":"open"}}}),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn an_agent_joins_only_a_group_its_owner_is_in() {
    let (c, _tmp, _) = center().await;
    c.set_token_verifier(verifier(true));
    create_by_member(&c).await;
    assert!(owner_not_member(
        call(&c, &member(), "group.invite_member", json!({"member_did":agent()})).await
    ));
    assert!(owner_not_member(
        call(&c, &agent(), "group.request_join", json!({})).await
    ));
    let state = c.groups.load(&group()).await.unwrap().unwrap();
    assert!(!state.members.contains_key(&agent().to_string()));
    assert!(notices(&c, &owner(), &member(), MailboxKind::RequestBox)
        .await
        .is_empty());

    call(&c, &owner(), "group.request_join", json!({}))
        .await
        .unwrap();
    let invited = call(
        &c,
        &member(),
        "group.invite_member",
        json!({"member_did":agent()}),
    )
    .await
    .unwrap();
    assert_eq!(invited["state"], "invited");
    assert!(notices(&c, &owner(), &member(), MailboxKind::RequestBox)
        .await
        .iter()
        .any(|n| n["action"] == "invite" && n["data"]["member_did"] == json!(agent())));
    let accepted = call(
        &c,
        &owner(),
        "group.accept_invitation",
        json!({"invitation_id":invited["invite_id"],"member_did":agent()}),
    )
    .await
    .unwrap();
    assert_eq!(accepted["state"], "active");
    let joined = call(&c, &private_agent(), "group.request_join", json!({}))
        .await
        .unwrap();
    assert_eq!(joined["state"], "active");
}

#[tokio::test]
async fn an_agent_creates_a_group_only_with_its_owner_in_it() {
    let (c, _tmp, _) = center().await;
    assert!(owner_not_member(
        call(&c, &agent(), "group.create", json!({"idempotency_key":"alone"})).await
    ));
    assert!(owner_not_member(
        call(
            &c,
            &agent(),
            "group.create",
            json!({"idempotency_key":"others","invitations":[{"member_did":member()}]}),
        )
        .await
    ));
    assert!(c.groups.load(&group()).await.unwrap().is_none());

    c.contact_mgr
        .update_contact(
            agent(),
            ContactPatch {
                access_level: Some(AccessGroupLevel::Allow),
                ..Default::default()
            },
            Some(owner()),
        )
        .await
        .unwrap();
    call(
        &c,
        &agent(),
        "group.create",
        json!({"idempotency_key":"with-owner","invitations":[{"member_did":owner()}]}),
    )
    .await
    .unwrap();
    let state = c.groups.load(&group()).await.unwrap().unwrap();
    assert_eq!(state.role(&agent()), Some(GroupRole::Owner));
    assert_eq!(state.role(&owner()), Some(GroupRole::Member));
}

#[tokio::test]
async fn agents_leave_a_group_with_their_owner() {
    let (c, _tmp, _) = center().await;
    c.set_token_verifier(verifier(true));
    create_by_member(&c).await;
    for d in [owner(), agent(), private_agent()] {
        call(&c, &d, "group.request_join", json!({}))
            .await
            .unwrap();
    }
    call(&c, &owner(), "group.leave", json!({})).await.unwrap();
    let state = c.groups.load(&group()).await.unwrap().unwrap();
    for d in [agent(), private_agent()] {
        assert_eq!(state.members[&d.to_string()].state, MemberStatus::Left);
    }
    let followed: Vec<_> = state
        .changes
        .iter()
        .filter(|change| change.action() == Some("entity.member_left_with_owner"))
        .collect();
    assert_eq!(followed.len(), 2);
    for change in followed {
        let id = ndn_lib::ObjId::new(change.data["message"]["obj_id"].as_str().unwrap()).unwrap();
        let event = c.load_message(&id).await.unwrap();
        let data = serde_json::to_value(&event.content.machine.unwrap().data).unwrap();
        assert_eq!(data["actor_did"], json!(owner()));
        assert_eq!(data["subject_did"], json!(change.subject));
    }

    call(&c, &owner(), "group.request_join", json!({}))
        .await
        .unwrap();
    call(&c, &agent(), "group.request_join", json!({}))
        .await
        .unwrap();
    call(
        &c,
        &member(),
        "group.remove_member",
        json!({"member_did":owner()}),
    )
    .await
    .unwrap();
    let state = c.groups.load(&group()).await.unwrap().unwrap();
    assert_eq!(state.members[&owner().to_string()].state, MemberStatus::Removed);
    assert_eq!(state.members[&agent().to_string()].state, MemberStatus::Left);
    assert_eq!(state.role(&member()), Some(GroupRole::Owner));
    assert!(owner_not_member(
        call(&c, &agent(), "group.request_join", json!({})).await
    ));
}

/// What the group says comes from the group: a member who blocked the one who acted hears it,
/// in the group's session, with no private conversation from that person. Only a block of the
/// group itself stops it.
#[tokio::test]
async fn what_the_group_says_reaches_a_member_who_blocked_the_one_who_acted() {
    let (c, _tmp, _) = center().await;
    create(&c, json!({})).await;
    join(&c, &member()).await;
    join(&c, &guest()).await;
    c.contact_mgr.block_contact(owner(), None, Some(member())).await.unwrap();
    c.contact_mgr.block_contact(group(), None, Some(guest())).await.unwrap();

    call(&c, &owner(), "group.transfer_owner", json!({"member_did":member()})).await.unwrap();
    call(&c, &owner(), "group.cancel_owner_transfer", json!({})).await.unwrap();
    call(&c, &owner(), "group.remove_member", json!({"member_did":member()})).await.unwrap();
    call(&c, &owner(), "group.remove_member", json!({"member_did":guest()})).await.unwrap();

    let said = group_notices(&c, &member()).await;
    let actions: Vec<_> = said.iter().map(|n| n["action"].as_str().unwrap()).collect();
    assert_eq!(actions, ["owner_transfer", "removed"]);
    assert!(said.iter().all(|n| n["by"] == json!(owner()) && n["group_did"] == json!(group())));

    let mailbox = MailboxAddress::new(member(), Some(session_key(&group(), None).unwrap())).unwrap();
    let records = c.msg_box_db.list_records(&mailbox, &MailboxKind::Inbox, None, false).await.unwrap();
    let removal = records.iter().find(|r| r.msg_kind == ndn_lib::MsgObjKind::Operation).unwrap();
    assert_eq!(removal.from, group());
    assert!(removal.tags.contains(&format!("group:{}", group().to_string())));

    for kind in [MailboxKind::Inbox, MailboxKind::RequestBox] {
        let private = notices(&c, &member(), &owner(), kind).await;
        assert!(private.iter().all(|n| n["action"] == "invite"), "{private:?}");
    }
    assert!(group_notices(&c, &guest()).await.is_empty(), "blocking the group is another matter");
}

#[tokio::test]
async fn owner_transfer_takes_effect_only_when_the_target_accepts() {
    let (c, _tmp, _) = center().await;
    create(&c, json!({})).await;
    join(&c, &member()).await;
    c.register_local_recipients([member()]);
    assert!(call(
        &c,
        &member(),
        "group.transfer_owner",
        json!({"member_did":member()})
    )
    .await
    .is_err());
    let first = call(
        &c,
        &owner(),
        "group.transfer_owner",
        json!({"member_did":member()}),
    )
    .await
    .unwrap();
    let offered = group_notices(&c, &member()).await;
    assert!(offered.iter().any(|n| n["action"] == "owner_transfer"
        && n["by"] == json!(owner())
        && n["data"]["transfer_id"] == first["transfer_id"]));
    call(&c, &owner(), "group.cancel_owner_transfer", json!({}))
        .await
        .unwrap();
    assert!(call(
        &c,
        &member(),
        "group.accept_owner_transfer",
        json!({"transfer_id":first["transfer_id"]})
    )
    .await
    .is_err());
    let second = call(
        &c,
        &owner(),
        "group.transfer_owner",
        json!({"member_did":member()}),
    )
    .await
    .unwrap();
    assert!(call(
        &c,
        &guest(),
        "group.accept_owner_transfer",
        json!({"transfer_id":second["transfer_id"]})
    )
    .await
    .is_err());
    assert_eq!(
        c.groups.load(&group()).await.unwrap().unwrap().owner,
        owner()
    );
    let result = call(
        &c,
        &member(),
        "group.accept_owner_transfer",
        json!({"transfer_id":second["transfer_id"]}),
    )
    .await
    .unwrap();
    assert_eq!(result["owner"], json!(member()));
    let state = c.groups.load(&group()).await.unwrap().unwrap();
    assert_eq!(state.owner, member());
    assert_eq!(state.role(&member()), Some(GroupRole::Owner));
    assert_eq!(state.role(&owner()), Some(GroupRole::Admin));
    assert!(state.pending_owner_transfer.is_none());
    assert_eq!(state.public_doc().unwrap()["owner"], json!(member()));
}

#[tokio::test]
async fn invitation_retries_follow_current_membership_instead_of_saved_operations() {
    let (c, _tmp, path) = center().await;
    create(&c, json!({"membership":{"join_policy":"open"}})).await;
    let first = call(
        &c,
        &owner(),
        "group.invite_member",
        json!({"member_did":member()}),
    )
    .await
    .unwrap();
    let first_request = json!({"invitation_id":first["invite_id"],"idempotency_key":"accept"});
    let accepted = call(
        &c,
        &member(),
        "group.accept_invitation",
        first_request.clone(),
    )
    .await
    .unwrap();
    assert_eq!(accepted["invitation_id"], first["invite_id"]);
    let seq = c.groups.load(&group()).await.unwrap().unwrap().group_seq;
    drop(c);
    let c = opened(&path).await;
    assert_eq!(
        call(
            &c,
            &member(),
            "group.accept_invitation",
            first_request.clone()
        )
        .await
        .unwrap(),
        accepted
    );
    assert_eq!(
        call(
            &c,
            &member(),
            "group.accept_invitation",
            json!({"invitation_id":first["invite_id"]})
        )
        .await
        .unwrap(),
        accepted
    );
    assert_eq!(
        c.groups.load(&group()).await.unwrap().unwrap().group_seq,
        seq
    );

    call(&c, &member(), "group.leave", json!({})).await.unwrap();
    assert!(call(
        &c,
        &member(),
        "group.accept_invitation",
        first_request.clone()
    )
    .await
    .is_err());
    let second = call(
        &c,
        &owner(),
        "group.invite_member",
        json!({"member_did":member()}),
    )
    .await
    .unwrap();
    assert!(call(
        &c,
        &member(),
        "group.accept_invitation",
        first_request.clone()
    )
    .await
    .is_err());
    let second_request = json!({"invitation_id":second["invite_id"],"idempotency_key":"accept"});
    let accepted_again = call(
        &c,
        &member(),
        "group.accept_invitation",
        second_request.clone(),
    )
    .await
    .unwrap();
    assert_eq!(accepted_again["epoch"], 2);
    assert!(
        call(&c, &member(), "group.accept_invitation", first_request)
            .await
            .is_err()
    );
    call(
        &c,
        &owner(),
        "group.remove_member",
        json!({"member_did":member()}),
    )
    .await
    .unwrap();
    assert!(call(
        &c,
        &member(),
        "group.accept_invitation",
        second_request.clone()
    )
    .await
    .is_err());
    let joined = call(&c, &member(), "group.request_join", json!({}))
        .await
        .unwrap();
    assert_eq!(joined["state"], "active");
    assert_eq!(joined["epoch"], 3);
    // The rejoin carries the request's own id, never the earlier invitation's.
    assert!(joined["invitation_id"].as_str().is_some_and(|id| !id.is_empty()));
    assert_ne!(joined["invitation_id"], second["invite_id"]);
    assert!(call(
        &c,
        &member(),
        "group.accept_invitation",
        second_request.clone()
    )
    .await
    .is_err());
    call(&c, &owner(), "group.delete", json!({})).await.unwrap();
    assert!(
        call(&c, &member(), "group.accept_invitation", second_request)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn invitations_reject_impersonation_reissued_revoked_and_expired_requests() {
    let (c, _tmp, _) = center().await;
    create(&c, json!({})).await;
    let first = call(
        &c,
        &owner(),
        "group.invite_member",
        json!({"member_did":member()}),
    )
    .await
    .unwrap();
    let first_request = json!({"invitation_id":first["invite_id"]});
    assert!(call(
        &c,
        &guest(),
        "group.accept_invitation",
        first_request.clone()
    )
    .await
    .is_err());
    assert!(call(
        &c,
        &guest(),
        "group.accept_invitation",
        json!({
            "invitation_id":first["invite_id"],"member_did":member()
        })
    )
    .await
    .is_err());
    assert_eq!(
        c.groups.load(&group()).await.unwrap().unwrap().members[&member().to_string()].state,
        MemberStatus::Invited
    );
    let second = call(
        &c,
        &owner(),
        "group.invite_member",
        json!({"member_did":member()}),
    )
    .await
    .unwrap();
    assert_ne!(first["invite_id"], second["invite_id"]);
    assert!(
        call(&c, &member(), "group.accept_invitation", first_request)
            .await
            .is_err()
    );
    call(
        &c,
        &owner(),
        "group.revoke_invite",
        json!({"member_did":member()}),
    )
    .await
    .unwrap();
    let revoked = call(
        &c,
        &member(),
        "group.accept_invitation",
        json!({"invitation_id":second["invite_id"]}),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(revoked, kRPC::RPCErrors::NoPermission(reason) if reason == "invitation-revoked")
    );
    let third = call(
        &c,
        &owner(),
        "group.invite_member",
        json!({"member_did":member()}),
    )
    .await
    .unwrap();
    let mut tx = c.groups.begin(&group()).await.unwrap();
    tx.state
        .members
        .get_mut(&member().to_string())
        .unwrap()
        .expires_at_ms = Some(MessageCenter::now_ms() - 1);
    tx.commit().await.unwrap();
    let expired = call(
        &c,
        &member(),
        "group.accept_invitation",
        json!({"invitation_id":third["invite_id"]}),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(expired, kRPC::RPCErrors::NoPermission(reason) if reason == "invitation-expired")
    );
    c.expire_group_invitations(&group()).await.unwrap();
    let expired = call(
        &c,
        &member(),
        "group.accept_invitation",
        json!({"invitation_id":third["invite_id"]}),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(expired, kRPC::RPCErrors::NoPermission(reason) if reason == "invitation-expired")
    );
    let fourth = call(
        &c,
        &owner(),
        "group.invite_member",
        json!({"member_did":member()}),
    )
    .await
    .unwrap();
    let accepted = call(
        &c,
        &member(),
        "group.accept_invitation",
        json!({"invitation_id":fourth["invite_id"]}),
    )
    .await
    .unwrap();
    assert_eq!(accepted["state"], "active");
    assert_eq!(accepted["epoch"], 1);
}

#[tokio::test]
async fn http_join_accepts_the_pending_invitation_and_reads_need_no_proofs() {
    let (c, _tmp, _) = center().await;
    create(&c, json!({})).await;
    let invite = call(
        &c,
        &owner(),
        "group.invite_member",
        json!({"member_did":member()}),
    )
    .await
    .unwrap();
    let request = |method: &str, path: String, body: &str| {
        Request::builder()
            .method(method)
            .uri(path)
            .header("host", "test.example")
            .header(
                "authorization",
                format!("Bearer {}", context(&member()).token.unwrap()),
            )
            .body(http_body(body.to_string()))
            .unwrap()
    };
    let mut sessions = request("GET", format!("/{}/sessions", group().to_string()), "");
    assert_eq!(
        crate::group_http::serve(&c, &mut sessions)
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    for invalid_id in [Value::Null, json!(42), json!("")] {
        let mut malformed = request(
            "PUT",
            format!("/{}/join", group().to_string()),
            &json!({"invitation_id":invalid_id}).to_string(),
        );
        assert_eq!(
            crate::group_http::serve(&c, &mut malformed)
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    let mut forged = request(
        "PUT",
        format!("/{}/join", group().to_string()),
        &json!({"invitation_id":invite["invite_id"],"member_did":guest()}).to_string(),
    );
    assert_eq!(
        crate::group_http::serve(&c, &mut forged)
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    let mut join = request("PUT", format!("/{}/join", group().to_string()), "");
    let response = crate::group_http::serve(&c, &mut join).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["state"], "active");
    let seq = c.groups.load(&group()).await.unwrap().unwrap().group_seq;
    let mut again = request(
        "PUT",
        format!("/{}/join", group().to_string()),
        &json!({"invitation_id":invite["invite_id"],"idempotency_key":"http-retry"}).to_string(),
    );
    let response = crate::group_http::serve(&c, &mut again).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let replayed: Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(replayed, body);
    assert_eq!(
        c.groups.load(&group()).await.unwrap().unwrap().group_seq,
        seq
    );
    let mut sessions = request("GET", format!("/{}/sessions", group().to_string()), "");
    let response = crate::group_http::serve(&c, &mut sessions).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut changes = request("GET", format!("/{}/changes", group().to_string()), "");
    assert_eq!(
        crate::group_http::serve(&c, &mut changes)
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
}

fn listed(result: &Value, state: &str) -> Vec<String> {
    let mut dids: Vec<String> = result["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["state"] == state)
        .map(|item| item["member_did"].as_str().unwrap().to_string())
        .collect();
    dids.sort();
    dids
}
fn sorted(dids: &[DID]) -> Vec<String> {
    let mut dids: Vec<String> = dids.iter().map(|d| d.to_string()).collect();
    dids.sort();
    dids
}

#[tokio::test]
async fn session_member_lists_respect_reader_scope_and_back_removal() {
    let (c, _tmp, _) = center().await;
    create(&c, json!({})).await;
    join(&c, &member()).await;
    let agent_invite = call(
        &c,
        &owner(),
        "group.invite_member",
        json!({"member_did":agent()}),
    )
    .await
    .unwrap();
    assert_eq!(agent_invite["state"], "active");
    call(&c,&owner(),"group.create_session",json!({"session_id":"desk","membership":"explicit","rule_overrides":{"allow_guests":true},"members":[member()]})).await.unwrap();
    let list = |d: DID, sid: Option<&'static str>| {
        let c = c.clone();
        async move {
            call(
                &c,
                &d,
                "group.list_session_members",
                json!({"session_id":sid}),
            )
            .await
        }
    };

    let main = list(owner(), None).await.unwrap();
    assert_eq!(main["complete"], true);
    assert_eq!(
        listed(&main, "included"),
        sorted(&[owner(), member(), agent()])
    );
    let desk = list(owner(), Some("desk")).await.unwrap();
    assert_eq!(listed(&desk, "included"), sorted(&[owner(), member()]));
    let me = desk["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["member_did"] == json!(owner()))
        .unwrap();
    assert_eq!(me["kind"], "group_member");
    assert_eq!(me["role"], "owner");
    assert!(list(agent(), Some("desk")).await.is_err());

    call(
        &c,
        &owner(),
        "group.invite_session_guest",
        json!({"session_id":"desk","member_did":guest()}),
    )
    .await
    .unwrap();
    let desk = list(owner(), Some("desk")).await.unwrap();
    assert_eq!(listed(&desk, "invited"), sorted(&[guest()]));
    let by_member = list(member(), Some("desk")).await.unwrap();
    assert_eq!(by_member["complete"], true);
    assert!(listed(&by_member, "invited").is_empty());
    assert!(list(guest(), Some("desk")).await.is_err());
    call(
        &c,
        &guest(),
        "group.accept_session_invitation",
        json!({"session_id":"desk"}),
    )
    .await
    .unwrap();
    let by_guest = list(guest(), Some("desk")).await.unwrap();
    assert_eq!(by_guest["complete"], false);
    assert_eq!(
        listed(&by_guest, "included"),
        sorted(&[owner(), member(), guest()])
    );
    let guest_item = by_guest["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["member_did"] == json!(guest()))
        .unwrap();
    assert_eq!(guest_item["kind"], "guest");
    assert!(guest_item["role"].is_null());
    assert!(list(guest(), None).await.is_err());

    // A guest sees who was added explicitly or has posted, not everyone a
    // `Roles` rule brings in.
    call(&c,&owner(),"group.create_session",json!({"session_id":"tickets","membership":{"roles":["owner","admin"]},"rule_overrides":{"allow_guests":true}})).await.unwrap();
    call(
        &c,
        &owner(),
        "group.invite_session_guest",
        json!({"session_id":"tickets","member_did":guest()}),
    )
    .await
    .unwrap();
    call(
        &c,
        &guest(),
        "group.accept_session_invitation",
        json!({"session_id":"tickets"}),
    )
    .await
    .unwrap();
    assert_eq!(
        listed(&list(guest(), Some("tickets")).await.unwrap(), "included"),
        sorted(&[guest()])
    );
    send(&c, &owner(), Some("tickets"), "how can we help?", 1).await;
    assert_eq!(
        listed(&list(guest(), Some("tickets")).await.unwrap(), "included"),
        sorted(&[owner(), guest()])
    );
    assert_eq!(
        listed(&list(owner(), Some("tickets")).await.unwrap(), "included"),
        sorted(&[owner(), guest()])
    );

    // The listed revision is what removal expects; the removed member drops
    // out of the list and can no longer read it.
    let desk = list(owner(), Some("desk")).await.unwrap();
    call(
        &c,
        &owner(),
        "group.remove_session_member",
        json!({"session_id":"desk","member_did":member(),"expected_revision":desk["revision"]}),
    )
    .await
    .unwrap();
    assert_eq!(
        listed(&list(owner(), Some("desk")).await.unwrap(), "included"),
        sorted(&[owner(), guest()])
    );
    assert!(list(member(), Some("desk")).await.is_err());
}

#[tokio::test]
async fn edit_capability_of_a_group_follows_its_edit_window() {
    use buckyos_api::MsgCenterHandler;

    let (c, _tmp, _) = center().await;
    let capability = |c: MessageCenter| async move {
        c.handle_get_edit_capability(message(&owner(), None, "hi", 1), context(&owner()))
            .await
            .unwrap()
    };

    // Not hosted here: the group's rules are unknown.
    let unknown = capability(c.clone()).await;
    assert!(!unknown.editable);
    assert_eq!(unknown.reason.as_deref(), Some("unknown"));

    create(&c, json!({})).await;
    let open = capability(c.clone()).await;
    assert!(open.editable);
    assert_eq!(open.edit_window_ms, None);

    let (windowed, _tmp, _) = center().await;
    create(
        &windowed,
        json!({"default_session":{"edit":{"edit_window_ms":60000}}}),
    )
    .await;
    let limited = capability(windowed).await;
    assert!(!limited.editable);
    assert_eq!(limited.reason.as_deref(), Some("group edit window"));
    assert_eq!(limited.edit_window_ms, Some(60000));
}

fn app_context(sub: &DID, appid: &str) -> RPCContext {
    let mut token = RPCSessionToken {
        token_type: RPCSessionTokenType::JWT,
        token: None,
        aud: None,
        exp: Some(buckyos_kit::buckyos_get_unix_timestamp() + 3600),
        iss: Some(buckyos_api::VERIFY_HUB_UNIQUE_ID.into()),
        jti: None,
        sub: Some(sub.to_string()),
        appid: Some(appid.into()),
        sudo: false,
        extra: HashMap::new(),
    };
    bind_token_principal_kind(&mut token, TokenPrincipalKind::App);
    bind_token_target(
        &mut token,
        &AuthTarget::App {
            app_instance_id: format!("{appid}@alice").parse().unwrap(),
        },
        TokenUse::Session,
    )
    .unwrap();
    RPCContext {
        token: Some(token.generate_jwt(None, &key(&owner())).unwrap()),
        from_ip: Some("127.0.0.1".parse().unwrap()),
        ..Default::default()
    }
}

#[tokio::test]
async fn an_agent_runtime_app_posts_group_messages_as_its_agent() {
    let (c, _tmp, _) = center().await;
    let helper = DID::new("web", "helper.test.example");
    c.set_token_verifier(Arc::new(Verifier {
        imports: Default::default(),
        agents: HashMap::from([(
            helper.clone(),
            ZoneAgentInfo {
                owner: owner(),
                allow_group: true,
            },
        )]),
    }));
    let msg = message(&helper, None, "hi", 1);
    let actor = c
        .group_message_actor(&app_context(&owner(), "helper.test.example"), &msg)
        .await
        .unwrap();
    assert_eq!(actor.did, helper);
    for ctx in [
        app_context(&owner(), "other.test.example"),
        app_context(&member(), "helper.test.example"),
        context(&owner()),
    ] {
        let err = c.group_message_actor(&ctx, &msg).await.unwrap_err();
        assert!(err.to_string().contains("sender-mismatch"), "{err}");
    }
}

#[test]
fn member_kind_comes_from_the_owner_document_not_the_zone_document() {
    use crate::group_service::member_entity_kind;
    let zone = DID::from_str("did:web:demo.buckyos.io").unwrap();
    let zone_doc = json!({"@context":["https://www.w3.org/ns/did/v1","https://buckyos.org/ns/zone/v1"],"id":zone,"owner":zone,"hostname":"demo.buckyos.io"});
    assert!(member_entity_kind(&zone, &zone_doc).is_err());
    let owner_doc = json!({"@context":["https://www.w3.org/ns/did/v1","https://buckyos.org/ns/owner/v1"],"id":zone,"name":"waterflier"});
    assert_eq!(member_entity_kind(&zone, &owner_doc).unwrap(), "user");
    let lucy = DID::from_str("did:web:lucy.demo.buckyos.io").unwrap();
    assert!(member_entity_kind(&lucy, &owner_doc).is_err());
}

pub(crate) mod attachment_buckets {
    use super::*;
    use crate::buckets::{BucketHost, Buckets};
    use buckyos_api::bucket_client::{BucketId, Origin};
    use buckyos_api::{MSG_CENTER_ATTACHMENTS_BUCKET, MSG_CENTER_MESSAGES_BUCKET};
    use named_store::NamedDataMgr;
    use ndn_lib::ObjId;

    /// An nfs-server of its own (no auth: msg-center's calls act with full
    /// access) declaring the msg-center buckets, and its named store.
    pub(crate) async fn bucket_host(dir: &std::path::Path) -> Buckets {
        bucket_host_state(dir).await.0
    }

    /// The bucket host and the nfs-server state behind it.
    async fn bucket_host_state(dir: &std::path::Path) -> (Buckets, nfs_server::state::SharedState) {
        let mut config = nfs_server::ServerConfig::new(dir.join("nfs"), vec![]);
        config.named_store = nfs_server::config::NamedStoreSource::Dir(dir.join("store"));
        config.bucket_specs = serde_json::from_value(json!({"msg-center": {
            "buckets": buckyos_api::msg_center_bucket_decls(),
            "storage_quota_mib": buckyos_api::MSG_CENTER_STORAGE_QUOTA_MIB,
        }}))
        .unwrap();
        let state = nfs_server::AppState::new(config).unwrap();
        let store = state.share.store(&state.config).await.unwrap().clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/kapi/nfs-server", listener.local_addr().unwrap());
        let app = nfs_server::build_router(state.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (Buckets { client: Arc::new(buckyos_api::BucketClient::new(kRPC::kRPC::new(&url, None))), store }, state)
    }

    async fn bound_center() -> (MessageCenter, TempDir, Buckets) {
        let (c, tmp, _) = center().await;
        let buckets = bucket_host(tmp.path()).await;
        c.set_bucket_host(BucketHost::Fixed(buckets.clone()));
        (c, tmp, buckets)
    }

    /// A file put in the store the way an upload leaves it, without any hold.
    pub(crate) async fn file(store: &NamedDataMgr, name: &str, data: &[u8]) -> ObjId {
        let chunk = ndn_lib::ChunkHasher::new(None).unwrap().calc_mix_chunk_id_from_bytes(data).unwrap();
        store.put_chunk(&chunk, data).await.unwrap();
        let (id, body) = ndn_lib::FileObject::new(name.to_string(), data.len() as u64, chunk.to_string()).gen_obj_id();
        store.put_object(&id, &body).await.unwrap();
        id
    }

    /// A file id whose content this Zone never had.
    fn absent(name: &str) -> ObjId {
        ndn_lib::FileObject::new(name.to_string(), 3, "mix256:absent".to_string()).gen_obj_id().0
    }

    fn with_refs(mut msg: MsgObject, ids: &[&ObjId]) -> MsgObject {
        for id in ids {
            msg.content.refs.push(ndn_lib::RefItem {
                role: ndn_lib::RefRole::Output,
                target: ndn_lib::RefTarget::DataObj { obj_id: (*id).clone(), uri_hint: None },
                label: Some(format!("{}.bin", &id.to_string()[7..15])),
            });
        }
        msg
    }

    fn direct(from: &DID, to: &DID, text: &str, created: u64) -> MsgObject {
        let mut msg = MsgObject { from: from.clone(), to: vec![to.clone()], kind: MsgObjKind::Chat, created_at_ms: created, ..Default::default() };
        msg.content.content = text.into();
        msg
    }

    async fn bound(b: &Buckets, bucket: &BucketId, key: &str) -> Option<String> {
        match b.client.get(bucket, key, None).await {
            Ok(binding) => binding.obj_id,
            Err(e) if buckyos_api::is_no_such_key(&e) => None,
            Err(e) => panic!("bucket.get {key}: {e}"),
        }
    }

    fn attachments() -> BucketId {
        crate::buckets::zone_bucket(MSG_CENTER_ATTACHMENTS_BUCKET)
    }

    fn messages() -> BucketId {
        crate::buckets::zone_bucket(MSG_CENTER_MESSAGES_BUCKET)
    }

    fn att_key(msg: &MsgObject, n: usize) -> String {
        format!("{}{n}", MessageCenter::attachment_prefix(&msg.gen_obj_id().0, msg))
    }

    async fn keys(b: &Buckets) -> usize {
        b.client.list_objects(&attachments(), &Default::default()).await.unwrap().items.len()
    }

    #[tokio::test]
    async fn messages_and_attachments_are_bound_where_they_are_stored() {
        let (c, _tmp, b) = bound_center().await;
        create(&c, json!({})).await;
        join(&c, &member()).await;
        call(&c, &owner(), "group.create_session", json!({"session_id":"files"})).await.unwrap();
        let only_group = file(&b.store, "a.txt", b"only in the group").await;
        let shared = file(&b.store, "b.txt", b"in the group and a direct message").await;
        let inbound = file(&b.store, "c.txt", b"dispatched to the owner").await;

        // Hosted group, local send and dispatch bind before they accept; a
        // group message's body stays in RDB, a stored message is bound too.
        let group_msg = with_refs(message(&owner(), Some("files"), "files", 1), &[&only_group, &shared]);
        assert!(c.accept_group_message(&actor(owner()), group_msg.clone(), None).await.unwrap().ok);
        let group_id = group_msg.gen_obj_id().0;
        assert!(att_key(&group_msg, 0).starts_with(&format!("{}/{}/", session_key(&group(), Some("files")).unwrap(), group_id.to_string())));
        assert_eq!(bound(&b, &attachments(), &att_key(&group_msg, 0)).await, Some(only_group.to_string()));
        assert_eq!(bound(&b, &attachments(), &att_key(&group_msg, 1)).await, Some(shared.to_string()));
        assert_eq!(bound(&b, &messages(), &group_id.to_string()).await, None);

        let dm = with_refs(direct(&owner(), &member(), "for you", 2), &[&shared]);
        let dm_id = c.post_send_internal(dm.clone(), None).await.unwrap().msg_id;
        let sent = MailboxAddress::new(owner(), Some(format!("dm:{}", member().to_string()))).unwrap();
        assert_eq!(att_key(&dm, 0), format!("{}/{}/0", sent, dm_id.to_string()));
        assert_eq!(bound(&b, &messages(), &dm_id.to_string()).await, Some(dm_id.to_string()));
        assert_eq!(bound(&b, &attachments(), &att_key(&dm, 0)).await, Some(shared.to_string()));
        let incoming = with_refs(direct(&member(), &owner(), "for you too", 3), &[&inbound]);
        assert!(c.handle_dispatch(incoming.clone(), None, None, context(&member())).await.unwrap().ok);
        assert_eq!(bound(&b, &attachments(), &att_key(&incoming, 0)).await, Some(inbound.to_string()));
        assert_eq!(keys(&b).await, 4);

        // A recall ends the group message: its keys go, the direct message keeps the shared file.
        let mut recall = message(&owner(), Some("files"), "", 4);
        recall.relates_to = Some(MsgRelation { rel: MsgRelType::Redact, target: group_id.clone(), key: None });
        assert!(c.accept_group_message(&actor(owner()), recall, None).await.unwrap().ok);
        c.purge_group_objects().await.unwrap();
        assert_eq!(bound(&b, &attachments(), &att_key(&group_msg, 0)).await, None);
        assert_eq!(bound(&b, &attachments(), &att_key(&group_msg, 1)).await, None);
        assert_eq!(bound(&b, &attachments(), &att_key(&dm, 0)).await, Some(shared.to_string()));
        assert_eq!(keys(&b).await, 2);

        // Content this Zone does not have fails a local send; a remote member's
        // attachment binds nothing whether or not the bytes happen to be here.
        // Only files and directories are attachments; a message not accepted
        // gives its keys up.
        let missing = absent("elsewhere.txt");
        assert!(c.post_send_internal(with_refs(direct(&owner(), &member(), "lost", 6), &[&missing]), None).await.is_err());
        let remote = GroupActor { did: member(), client: None, remote: true };
        let from_afar = with_refs(message(&member(), None, "from afar", 7), &[&missing, &inbound]);
        assert!(c.accept_group_message(&remote, from_afar.clone(), None).await.unwrap().ok);
        assert_eq!(bound(&b, &attachments(), &att_key(&from_afar, 0)).await, None);
        assert_eq!(bound(&b, &attachments(), &att_key(&from_afar, 1)).await, None);
        let quoted = with_refs(direct(&owner(), &member(), "a message ref", 8), &[&dm_id]);
        c.post_send_internal(quoted.clone(), None).await.unwrap();
        assert_eq!(bound(&b, &attachments(), &att_key(&quoted, 0)).await, None);
        let outsider = with_refs(message(&guest(), None, "not a member", 9), &[&shared]);
        assert!(!c.accept_group_message(&actor(guest()), outsider.clone(), None).await.unwrap().ok);
        assert_eq!(bound(&b, &attachments(), &att_key(&outsider, 0)).await, None);
        assert!(!c.accept_group_message(&actor(guest()), outsider.clone(), None).await.unwrap().ok);
        assert_eq!(bound(&b, &attachments(), &att_key(&outsider, 0)).await, None);
    }

    async fn read(c: &MessageCenter, ctx: &RPCContext, id: &ObjId, context: Option<&str>) -> (StatusCode, Vec<u8>) {
        let mut uri = format!("{}{}/content", crate::object_access::OBJECTS_PATH, id.to_string());
        if let Some(context) = context {
            let encoded: String = context.bytes().map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            }).collect();
            uri.push_str(&format!("?context_path={encoded}"));
        }
        let req: Request<TestBody> = Request::builder()
            .uri(uri)
            .header("authorization", format!("Bearer {}", ctx.token.as_deref().unwrap()))
            .body(http_body(""))
            .unwrap();
        let response = crate::object_access::serve(c, &req).await.unwrap();
        let status = response.status();
        (status, response.into_body().collect().await.unwrap().to_bytes().to_vec())
    }

    /// D24: this route shares the Desktop origin; an attachment never runs on it.
    #[tokio::test]
    async fn attachment_content_never_runs_on_the_origin() {
        let (c, _tmp, b) = bound_center().await;
        for (name, expected, disposition) in [
            ("page.html", "application/octet-stream", "attachment"),
            ("logo.svg", "image/svg+xml", "inline"),
            ("photo.png", "image/png", "inline"),
        ] {
            let id = file(&b.store, name, b"<script>alert(1)</script>").await;
            let dm = with_refs(direct(&owner(), &member(), name, 1), &[&id]);
            let msg_id = dm.gen_obj_id().0;
            assert!(c.handle_dispatch(dm, None, None, context(&owner())).await.unwrap().ok);
            let uri = format!("{}{}/content?context_path={}", crate::object_access::OBJECTS_PATH, id.to_string(), msg_id.to_string());
            let req: Request<TestBody> = Request::builder()
                .uri(uri)
                .header("authorization", format!("Bearer {}", context(&member()).token.as_deref().unwrap()))
                .body(http_body(""))
                .unwrap();
            let response = crate::object_access::serve(&c, &req).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{name}");
            let h = response.headers();
            assert_eq!(h["content-type"], expected, "{name}");
            assert!(h["content-disposition"].to_str().unwrap().starts_with(disposition), "{name}");
            assert_eq!(h["x-content-type-options"], "nosniff");
            assert_eq!(h["referrer-policy"], "no-referrer");
            assert!(h["content-security-policy"].to_str().unwrap().starts_with("sandbox"), "{name}");
        }
    }

    /// G2: a remote sender names an object that happens to be in this Zone. The
    /// message is received; nothing it references becomes readable through it.
    #[tokio::test]
    async fn a_remote_message_cannot_open_a_local_object() {
        let (c, _tmp, b) = bound_center().await;
        create(&c, json!({})).await;
        join(&c, &member()).await;
        let secret = file(&b.store, "secret.txt", b"someone's private bytes").await;

        // (1) An outside DID sends a Zone user a signed message referencing it.
        c.register_local_recipients([member()]);
        let incoming = with_refs(direct(&guest(), &member(), "read this", 1), &[&secret]);
        let incoming_id = incoming.gen_obj_id().0;
        let target = "https://local/inbox".to_string();
        assert!(c.dispatch_to_receiver(incoming.clone(), None, member(), target).await.unwrap().ok);
        assert_eq!(bound(&b, &attachments(), &att_key(&incoming, 0)).await, None);
        assert_eq!(read(&c, &context(&member()), &secret, Some(&incoming_id.to_string())).await.0, StatusCode::NOT_FOUND);
        assert_eq!(read(&c, &context(&member()), &secret, None).await.0, StatusCode::NOT_FOUND);
        let params = json!({"obj_id": secret.to_string(), "context_path": incoming_id.to_string()});
        assert!(c.collect_attachment(params, &account(MEMBER_ACCOUNT)).await.is_err());

        // (2) A remote member of a hosted group sends one and reads it back as an External.
        let remote = GroupActor { did: member(), client: None, remote: true };
        let post = with_refs(message(&member(), None, "see attached", 2), &[&secret]);
        let post_id = post.gen_obj_id().0;
        assert!(c.accept_group_message(&remote, post.clone(), None).await.unwrap().ok);
        assert_eq!(bound(&b, &attachments(), &att_key(&post, 0)).await, None);
        let session = session_key(&group(), None).unwrap();
        let through = format!("{session}/{}", post_id.to_string());
        assert_eq!(read(&c, &context(&member()), &secret, Some(&through)).await.0, StatusCode::NOT_FOUND);
        assert_eq!(read(&c, &context(&owner()), &secret, Some(&through)).await.0, StatusCode::NOT_FOUND);

        // A local send of what the sender really holds is unchanged.
        let dm = with_refs(direct(&owner(), &member(), "mine", 3), &[&secret]);
        c.post_send_internal(dm.clone(), None).await.unwrap();
        assert_eq!(bound(&b, &attachments(), &att_key(&dm, 0)).await, Some(secret.to_string()));
    }

    /// N1: being named by a message in one's mailbox or group is no grant. Only a message
    /// whose binding holds the object lets a user send it on.
    #[tokio::test]
    async fn a_message_that_only_names_an_object_cannot_be_reissued() {
        let (c, _tmp, b) = bound_center().await;
        c.set_token_verifier(verifier(false));
        create(&c, json!({})).await;
        join(&c, &member()).await;
        c.register_local_recipients([member()]);
        let secret = file(&b.store, "secret.txt", b"someone's private bytes").await;

        // A private message from outside names it; its recipient tries to reissue it.
        let incoming = with_refs(direct(&guest(), &member(), "read this", 1), &[&secret]);
        assert!(c.dispatch_to_receiver(incoming, None, member(), "https://local/inbox".to_string()).await.unwrap().ok);
        let resend = with_refs(direct(&member(), &owner(), "as if it were mine", 2), &[&secret]);
        assert!(c.handle_post_send(resend.clone(), None, context(&member())).await.is_err());
        assert_eq!(bound(&b, &attachments(), &att_key(&resend, 0)).await, None);
        assert_eq!(read(&c, &context(&member()), &secret, Some(&resend.gen_obj_id().0.to_string())).await.0, StatusCode::NOT_FOUND);

        // A remote group member names it; another member tries the same.
        let remote = GroupActor { did: guest(), client: None, remote: true };
        call(&c, &owner(), "group.add_member", json!({"member_did": guest()})).await.ok();
        let post = with_refs(message(&guest(), None, "see attached", 3), &[&secret]);
        c.accept_group_message(&remote, post, None).await.unwrap();
        let resend = with_refs(direct(&owner(), &member(), "from the group", 4), &[&secret]);
        assert!(c.handle_post_send(resend.clone(), None, context(&owner())).await.is_err());
        assert_eq!(bound(&b, &attachments(), &att_key(&resend, 0)).await, None);

        // What the binding holds is sent on as before, from a message or a group.
        let mine = file(&b.store, "mine.txt", b"really sent").await;
        let dm = with_refs(direct(&owner(), &member(), "mine", 5), &[&mine]);
        assert!(c.handle_dispatch(dm, None, None, context(&owner())).await.unwrap().ok);
        let forward = with_refs(direct(&member(), &owner(), "forward", 6), &[&mine]);
        c.handle_post_send(forward.clone(), None, context(&member())).await.expect("legitimate forward");
        assert_eq!(bound(&b, &attachments(), &att_key(&forward, 0)).await, Some(mine.to_string()));
        let shared = file(&b.store, "shared.txt", b"group file").await;
        let post = with_refs(message(&owner(), None, "shared", 7), &[&shared]);
        assert!(c.accept_group_message(&actor(owner()), post, None).await.unwrap().ok);
        let onward = with_refs(direct(&member(), &owner(), "from the group", 8), &[&shared]);
        c.handle_post_send(onward.clone(), None, context(&member())).await.expect("legitimate group forward");
        assert_eq!(bound(&b, &attachments(), &att_key(&onward, 0)).await, Some(shared.to_string()));
    }

    #[tokio::test]
    async fn attachments_are_read_through_the_binding_of_their_message() {
        let (c, _tmp, b) = bound_center().await;
        let photo = file(&b.store, "photo.png", b"pixels").await;
        let dm = with_refs(direct(&owner(), &member(), "look", 1), &[&photo]);
        let dm_id = dm.gen_obj_id().0;
        assert!(c.handle_dispatch(dm.clone(), None, None, context(&owner())).await.unwrap().ok);
        let other = direct(&owner(), &member(), "no attachment", 2);
        assert!(c.handle_dispatch(other.clone(), None, None, context(&owner())).await.unwrap().ok);

        let (status, body) = read(&c, &context(&member()), &photo, Some(&dm_id.to_string())).await;
        assert_eq!((status, body.as_slice()), (StatusCode::OK, &b"pixels"[..]));
        // A named message must reference the object and be readable by the caller.
        assert_eq!(read(&c, &context(&member()), &photo, Some(&other.gen_obj_id().0.to_string())).await.0, StatusCode::NOT_FOUND);
        assert_eq!(read(&c, &context(&guest()), &photo, Some(&dm_id.to_string())).await.0, StatusCode::NOT_FOUND);
        // Unnamed, it is a message of the caller's own mailboxes.
        let (status, body) = read(&c, &context(&member()), &photo, None).await;
        assert_eq!((status, body.as_slice()), (StatusCode::OK, &b"pixels"[..]));
        assert_eq!(read(&c, &context(&guest()), &photo, None).await.0, StatusCode::NOT_FOUND);
        // The binding decides: without it the stored content is not served.
        b.client.delete(&attachments(), &att_key(&dm, 0), None).await.unwrap();
        assert_eq!(read(&c, &context(&member()), &photo, Some(&dm_id.to_string())).await.0, StatusCode::NOT_FOUND);
        assert_eq!(read(&c, &context(&member()), &photo, None).await.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn an_agent_runtime_reads_what_its_agent_received_by_object_id() {
        let (c, _tmp, b) = bound_center().await;
        let helper = DID::new("web", "helper.test.example");
        c.set_token_verifier(Arc::new(Verifier {
            imports: Default::default(),
            agents: HashMap::from([(helper.clone(), ZoneAgentInfo { owner: owner(), allow_group: true })]),
        }));
        c.register_local_recipients([helper.clone()]);
        // Someone other than the owner sends the owner's Agent a photo.
        let photo = file(&b.store, "photo.png", b"pixels").await;
        let dm = with_refs(direct(&member(), &helper, "what is this?", 1), &[&photo]);
        assert!(c.handle_dispatch(dm, None, None, context(&member())).await.unwrap().ok);

        let (status, body) = read(&c, &app_context(&owner(), "helper.test.example"), &photo, None).await;
        assert_eq!((status, body.as_slice()), (StatusCode::OK, &b"pixels"[..]));
        // Another App of the owner is no Agent: the owner's own mailboxes do not have it.
        assert_eq!(read(&c, &app_context(&owner(), "other.test.example"), &photo, None).await.0, StatusCode::NOT_FOUND);
    }

    /// The session of a zone user: an account name as the token subject.
    fn account(name: &str) -> RPCContext {
        let mut token = RPCSessionToken::from_string(context(&member()).token.as_deref().unwrap()).unwrap();
        token.sub = Some(name.to_string());
        token.token = None;
        RPCContext {
            token: Some(token.generate_jwt(None, &key(&owner())).unwrap()),
            from_ip: Some("127.0.0.1".parse().unwrap()),
            ..Default::default()
        }
    }

    fn display_key(id: &ObjId) -> String {
        format!("{}{}", crate::buckets::display_prefix(&group()).unwrap(), id.to_string())
    }

    fn display_context(session: Option<&str>) -> String {
        format!("{}/_display", session_key(&group(), session).unwrap())
    }

    #[tokio::test]
    async fn display_files_are_bound_while_a_display_shows_them() {
        let (c, _tmp, b) = bound_center().await;
        let rules = file(&b.store, "rules.pdf", b"house rules").await;
        let faq = file(&b.store, "faq.pdf", b"ticket faq").await;
        let menu = file(&b.store, "menu.pdf", b"new menu").await;
        let created = call(&c, &owner(), "group.create", json!({"idempotency_key":"create",
            "sessions":[{"session_id":"tickets","rule_overrides":{"display":{"files":[{"title":"FAQ","obj_id":faq}]}}}],
            "configuration":{"display":{"files":[{"title":"Rules","obj_id":rules}]}}}))
            .await
            .unwrap();
        join(&c, &member()).await;
        assert_eq!(bound(&b, &attachments(), &display_key(&rules)).await, Some(rules.to_string()));
        assert_eq!(bound(&b, &attachments(), &display_key(&faq)).await, Some(faq.to_string()));

        // A member reads a file through a Session whose display shows it; a
        // Session's own files replace the group's.
        let (status, body) = read(&c, &context(&member()), &rules, Some(&display_context(None))).await;
        assert_eq!((status, body.as_slice()), (StatusCode::OK, &b"house rules"[..]));
        assert_eq!(read(&c, &context(&member()), &faq, Some(&display_context(Some("tickets")))).await.0, StatusCode::OK);
        assert_eq!(read(&c, &context(&member()), &rules, Some(&display_context(Some("tickets")))).await.0, StatusCode::NOT_FOUND);
        assert_eq!(read(&c, &context(&member()), &faq, Some(&display_context(None))).await.0, StatusCode::NOT_FOUND);
        assert_eq!(read(&c, &context(&guest()), &rules, Some(&display_context(None))).await.0, StatusCode::NOT_FOUND);

        // Replacing the group's files binds the new one and unbinds the old.
        let patch = json!({"expected_revision":created["revision"],"idempotency_key":"menu","patch":{"display":{"files":[{"title":"Menu","obj_id":menu}]}}});
        let applied = call(&c, &owner(), "group.apply_config", patch).await.unwrap();
        assert_eq!(bound(&b, &attachments(), &display_key(&rules)).await, None);
        assert_eq!(bound(&b, &attachments(), &display_key(&menu)).await, Some(menu.to_string()));
        assert_eq!(read(&c, &context(&member()), &rules, Some(&display_context(None))).await.0, StatusCode::NOT_FOUND);
        assert_eq!(read(&c, &context(&member()), &menu, Some(&display_context(None))).await.0, StatusCode::OK);

        // A file this Zone does not have is refused, and nothing changes.
        let missing = absent("elsewhere.pdf");
        let patch = json!({"expected_revision":applied["revision"],"idempotency_key":"lost","patch":{"display":{"files":[{"title":"Lost","obj_id":missing}]}}});
        let refused = call(&c, &owner(), "group.apply_config", patch).await.unwrap_err();
        assert_eq!(buckyos_api::bucket_error_code(&refused), Some("content_not_available"), "{refused}");
        assert_eq!(bound(&b, &attachments(), &display_key(&menu)).await, Some(menu.to_string()));
        assert_eq!(read(&c, &context(&member()), &menu, Some(&display_context(None))).await.0, StatusCode::OK);

        // A deleted Session's files and a deleted group's go.
        let revision = c.groups.load(&group()).await.unwrap().unwrap().sessions["tickets"].revision.clone();
        call(&c, &owner(), "group.delete_session", json!({"session_id":"tickets","expected_revision":revision})).await.unwrap();
        assert_eq!(bound(&b, &attachments(), &display_key(&faq)).await, None);
        call(&c, &owner(), "group.delete", json!({})).await.unwrap();
        assert_eq!(bound(&b, &attachments(), &display_key(&menu)).await, None);
    }

    #[tokio::test]
    async fn a_collected_attachment_outlives_the_message() {
        let (c, _tmp, b) = bound_center().await;
        create(&c, json!({})).await;
        join(&c, &member()).await;
        let report = file(&b.store, "report.pdf", b"%PDF").await;
        let shared = with_refs(message(&owner(), None, "the report", 1), &[&report]);
        let shared_id = shared.gen_obj_id().0;
        assert!(c.accept_group_message(&actor(owner()), shared.clone(), None).await.unwrap().ok);
        let context_path = format!("{}/{}", session_key(&group(), None).unwrap(), shared_id.to_string());

        let params = json!({"obj_id": report, "context_path": context_path});
        let collected = c.collect_attachment(params.clone(), &account(MEMBER_ACCOUNT)).await.unwrap();
        let dst = BucketId::user("msg-center", MEMBER_ACCOUNT, "collected").unwrap();
        let dst_key = format!("{}/0/{}", shared_id.to_string(), shared.content.refs[0].label.as_deref().unwrap());
        assert_eq!(collected, json!({"bucket_id": dst.to_string(), "key": dst_key}));
        let binding = b.client.get(&dst, &dst_key, None).await.unwrap();
        assert_eq!(binding.obj_id, Some(report.to_string()));
        let Origin { author, source, .. } = binding.origin.clone().unwrap();
        assert_eq!((author, source), (owner().to_string(), format!("cyfs://{}", shared_id.to_string())));
        // Collecting again keeps the same copy.
        assert_eq!(c.collect_attachment(params.clone(), &account(MEMBER_ACCOUNT)).await.unwrap(), collected);
        assert_eq!(b.client.get(&dst, &dst_key, None).await.unwrap().version, binding.version);

        // A recall unbinds the conversation's copy, not the collected one.
        let mut recall = message(&owner(), None, "", 2);
        recall.relates_to = Some(MsgRelation { rel: MsgRelType::Redact, target: shared_id.clone(), key: None });
        assert!(c.accept_group_message(&actor(owner()), recall, None).await.unwrap().ok);
        c.purge_group_objects().await.unwrap();
        assert_eq!(bound(&b, &attachments(), &att_key(&shared, 0)).await, None);
        assert_eq!(bound(&b, &dst, &dst_key).await, Some(report.to_string()));
        // What the caller cannot read, or no longer can, is not collected.
        assert!(c.collect_attachment(params, &account(MEMBER_ACCOUNT)).await.is_err());
        let dm = with_refs(direct(&owner(), &member(), "private", 3), &[&report]);
        assert!(c.handle_dispatch(dm.clone(), None, None, context(&owner())).await.unwrap().ok);
        let dm_params = json!({"obj_id": report, "context_path": dm.gen_obj_id().0.to_string()});
        assert!(c.collect_attachment(dm_params.clone(), &account(GUEST_ACCOUNT)).await.is_err());
        assert!(c.collect_attachment(dm_params, &account(MEMBER_ACCOUNT)).await.is_ok());
    }

    #[tokio::test]
    async fn a_saved_attachment_is_handed_to_its_reader_and_nothing_else() {
        let (c, tmp, _) = center().await;
        let (b, nfs) = bucket_host_state(tmp.path()).await;
        c.set_bucket_host(BucketHost::Fixed(b.clone()));
        create(&c, json!({})).await;
        join(&c, &member()).await;
        let report = file(&b.store, "report.pdf", b"%PDF").await;
        let notes = file(&b.store, "notes.txt", b"inside the folder").await;
        let mut trip = ndn_lib::DirObject::new(Some("trip".into()));
        trip.object_map.body.insert("notes.txt".into(), ndn_lib::SimpleMapItem::ObjId(notes.clone()));
        let (trip_id, trip_body) = trip.gen_obj_id().unwrap();
        b.store.put_object(&trip_id, &trip_body).await.unwrap();
        let shared = with_refs(message(&owner(), None, "files", 1), &[&report, &trip_id]);
        let shared_id = shared.gen_obj_id().0;
        assert!(c.accept_group_message(&actor(owner()), shared, None).await.unwrap().ok);
        let context_path = format!("{}/{}", session_key(&group(), None).unwrap(), shared_id.to_string());

        let reader = account(MEMBER_ACCOUNT);
        let token = RPCSessionToken::from_string(reader.token.as_deref().unwrap()).unwrap();
        let app = buckyos_api::validate_verify_hub_token_claims(&token, TokenUse::Session).unwrap().target.canonical_key();
        let principal = nfs_server::ndm::Principal::new(MEMBER_ACCOUNT.into(), app.clone(), app, None);
        let held = |id: &ObjId| nfs_server::ndm::holds(&nfs, &principal, &id.to_string());
        let save = |params: Value| c.prepare_save_attachment(params, &reader);

        // A file, a folder, and a file inside the folder, each handed over exactly.
        assert!(!held(&report));
        let saved = save(json!({"obj_id": report, "context_path": context_path})).await.unwrap();
        assert_eq!(saved, json!({"obj_id": report.to_string(), "kind": "file"}));
        assert!(held(&report));
        let saved = save(json!({"obj_id": trip_id, "context_path": context_path})).await.unwrap();
        assert_eq!(saved, json!({"obj_id": trip_id.to_string(), "kind": "dir"}));
        assert!(held(&trip_id) && !held(&notes));
        let saved = save(json!({"obj_id": trip_id, "context_path": context_path, "inner_path": "notes.txt"})).await.unwrap();
        assert_eq!(saved, json!({"obj_id": notes.to_string(), "kind": "file"}));
        assert!(held(&notes));

        // Nothing outside what the caller reads through this message.
        for bad in ["../notes.txt", "missing.txt"] {
            assert!(save(json!({"obj_id": trip_id, "context_path": context_path, "inner_path": bad})).await.is_err(), "{bad}");
        }
        let other = file(&b.store, "other.bin", b"not in the message").await;
        assert!(save(json!({"obj_id": other, "context_path": context_path})).await.is_err());
        assert!(!held(&other));
        let params = json!({"obj_id": report, "context_path": context_path});
        assert!(c.prepare_save_attachment(params, &account(GUEST_ACCOUNT)).await.is_err());
    }

    #[tokio::test]
    async fn outgoing_attachments_require_a_caller_grant_before_anything_is_bound() {
        let (c, _tmp, b) = bound_center().await;
        let verifier = verifier(false);
        c.set_token_verifier(verifier.clone());
        let known = file(&b.store, "private.txt", b"another target owns this").await;
        let attempt = with_refs(direct(&owner(), &member(), "guess", 1), &[&known]);
        assert!(c.handle_post_send(attempt.clone(), None, context(&owner())).await.is_err());
        assert_eq!(bound(&b, &attachments(), &att_key(&attempt, 0)).await, None);
        assert!(c.msg_box_db.list_message_records(&attempt.gen_obj_id().0).await.unwrap().is_empty());

        // A verified, complete import belongs to this caller's canonical target.
        verifier.imports.write().unwrap().insert((owner().to_string(), known.to_string()));
        c.handle_post_send(attempt.clone(), None, context(&owner())).await.expect("accept imported message");
        assert_eq!(bound(&b, &attachments(), &att_key(&attempt, 0)).await, Some(known.to_string()));
        verifier.imports.write().unwrap().clear();
        // The existing readable sent message remains a legitimate source.
        c.handle_post_send(with_refs(direct(&owner(), &member(), "forward", 2), &[&known]), None, context(&owner())).await.unwrap();

        // A group member can reuse a visible attachment, without an NDM import;
        // recall revokes that source before a new message can bind it.
        create(&c, json!({})).await;
        join(&c, &member()).await;
        let group_file = file(&b.store, "group.txt", b"group-only").await;
        let shared = with_refs(message(&owner(), None, "group file", 3), &[&group_file]);
        let shared_id = shared.gen_obj_id().0;
        assert!(c.accept_group_message(&actor(owner()), shared, None).await.unwrap().ok);
        let forward = with_refs(direct(&member(), &owner(), "forward group", 4), &[&group_file]);
        c.authorize_outgoing_attachments(&context(&member()), &forward).await.unwrap();
        let mut recall = message(&owner(), None, "", 5);
        recall.relates_to = Some(MsgRelation { rel: MsgRelType::Redact, target: shared_id, key: None });
        assert!(c.accept_group_message(&actor(owner()), recall, None).await.unwrap().ok);
        assert!(c.handle_post_send(forward.clone(), None, context(&member())).await.is_err());
        assert_eq!(bound(&b, &attachments(), &att_key(&forward, 0)).await, None);
    }
}

#[tokio::test]
async fn panel_declarations_display_and_hook_secrets_follow_the_extension_contract() {
    let (c, _tmp, _) = center().await;
    let created = call(&c, &owner(), "group.create", json!({"idempotency_key":"create",
        "sessions":[{"session_id":"tickets","template":"support"},{"session_id":"plain","rule_overrides":{"display":{"links":[{"title":"Runbook","url":"https://wiki.test.example/r"}]}}}],
        "configuration":{
        "required_features":["panels"],
        "extensions":{"panels":[
            {"id":"crm","title":"CRM","entry_url":"https://crm.test.example/panel?x=1"},
            {"id":"tickets-view","title":"Tickets","entry_url":"https://crm-test.example/tickets","scope":{"sessions":["tickets"]}}
        ]},
        "display":{"announcement":"Welcome","links":[{"title":"Docs","url":"https://docs.test.example/"}],"featured_members":[owner()]},
        "session_templates":{"support":{"membership":{"roles":["owner","admin"]},"rules":{"panels":["crm"],"display":{"announcement":"Support hours 9-5"}}}}
    }}))
    .await
    .unwrap();
    assert!(created.get("hook_secrets").is_none());
    let sessions = c.group_sessions(&actor(owner()), &group()).await.unwrap();
    let items = sessions["items"].as_array().unwrap();
    let by_id = |id: Option<&str>| {
        items
            .iter()
            .find(|i| i["session_id"].as_str() == id)
            .unwrap()
            .clone()
    };
    let default = by_id(None);
    assert_eq!(default["panels"], json!([{"id":"crm","title":"CRM","entry_url":"https://crm.test.example/panel?x=1"}]));
    assert_eq!(default["display"]["announcement"], "Welcome");
    assert_eq!(default["display"]["links"][0]["title"], "Docs");
    assert_eq!(default["display"]["featured_members"], json!([owner()]));
    let tickets = by_id(Some("tickets"));
    assert_eq!(tickets["panels"].as_array().unwrap().len(), 2);
    assert_eq!(tickets["panels"][1]["id"], "tickets-view");
    assert_eq!(tickets["display"]["announcement"], "Support hours 9-5");
    assert_eq!(tickets["display"]["links"][0]["title"], "Docs");
    let plain = by_id(Some("plain"));
    assert_eq!(plain["panels"].as_array().unwrap().len(), 1);
    assert_eq!(plain["display"]["links"][0]["title"], "Runbook");
    assert_eq!(plain["display"]["announcement"], "Welcome");
    let doc = call(&c, &owner(), "group.get_doc", json!({})).await.unwrap();
    assert!(doc.get("panels").is_none() && doc.get("extensions").is_none());

    let mut revision = created["revision"].as_str().unwrap().to_string();
    let rejected = |key: &str, patch: Value, reason: &str| {
        let c = c.clone();
        let revision = revision.clone();
        let key = key.to_string();
        let reason = reason.to_string();
        async move {
            let err = call(&c, &owner(), "group.apply_config", json!({"expected_revision":revision,"idempotency_key":key,"patch":patch}))
                .await
                .err()
                .map(|e| e.to_string())
                .unwrap_or_default();
            assert!(err.contains(&reason), "{key}: {err}");
        }
    };
    let panel = |id: &str, url: &str| json!({"id":id,"title":"P","entry_url":url});
    rejected("foreign", json!({"extensions":{"panels":[panel("evil","https://evil.example/p")]}}), "untrusted-origin").await;
    rejected("suffix-only", json!({"extensions":{"panels":[panel("x","https://test.example/p")]}}), "untrusted-origin").await;
    rejected("lookalike", json!({"extensions":{"panels":[panel("x","https://crm.test.example.attacker.net/p")]}}), "untrusted-origin").await;
    rejected("http", json!({"extensions":{"panels":[panel("x","http://crm.test.example/p")]}}), "untrusted-origin").await;
    rejected("bad-id", json!({"extensions":{"panels":[panel("Bad_ID","https://crm.test.example/p")]}}), "invalid-panel-decl:id").await;
    rejected("dup", json!({"extensions":{"panels":[panel("a","https://crm.test.example/p"),panel("a","https://crm.test.example/q")]}}), "invalid-panel-decl:id").await;
    rejected("unknown-session", json!({"extensions":{"panels":[panel("crm","https://crm.test.example/p"),{"id":"a","title":"A","entry_url":"https://crm.test.example/p","scope":{"sessions":["nope"]}}]}}), "unknown-session").await;
    rejected("unknown-ref", json!({"default_session":{"panels":["ghost"]}}), "unknown-panel:ghost").await;
    rejected("display-http", json!({"display":{"links":[{"title":"x","url":"http://docs.test.example/"}]}}), "invalid-display-link").await;
    rejected("display-member", json!({"display":{"featured_members":[guest()]}}), "invalid-display-member").await;
    rejected("hook-bad-service", json!({"default_session":{"hooks":[{"point":"post","service":"ftp://x","on_unavailable":"deny","timeout_ms":1000}]}}), "invalid-hook-service").await;
    let many: Vec<Value> = (0..9).map(|i| panel(&format!("p{i}"), "https://crm.test.example/p")).collect();
    rejected("too-many", json!({"extensions":{"panels":many}}), "too-many").await;

    let applied = call(&c, &owner(), "group.apply_config", json!({"expected_revision":revision,"idempotency_key":"hooks","patch":{"extensions":{"panels":[panel("crm","https://crm.test.example/p")]},"session_templates":{"support":{"rules":{"hooks":[{"point":"join","service":"https://crm.test.example/hook","on_unavailable":"native_only","timeout_ms":1000}]}}}}}))
        .await
        .unwrap();
    assert_eq!(applied["hook_secrets"][0]["scope"], "template:support");
    let secret = applied["hook_secrets"][0]["secret"].as_str().unwrap().to_string();
    assert_eq!(secret.len(), 43);
    revision = applied["revision"].as_str().unwrap().to_string();
    let config = call(&c, &owner(), "group.get_config", json!({})).await.unwrap();
    assert!(config["session_templates"]["support"]["rules"]["hooks"][0].get("secret").is_none());
    assert_eq!(config["extensions"]["panels"].as_array().unwrap().len(), 1);
    let events = call(&c, &owner(), "group.list_events", json!({})).await.unwrap();
    assert!(events.to_string().contains("entity.config_changed") && !events.to_string().contains(&secret));
    let stored = c.groups.load(&group()).await.unwrap().unwrap();
    assert_eq!(stored.configuration["session_templates"]["support"]["rules"]["hooks"][0]["secret"], json!(secret));
    // Tickets uses the template's hook; rotating through the Session reaches the template.
    let rotated = call(&c, &owner(), "group.rotate_hook_secret", json!({"session_id":"tickets","index":0}))
        .await
        .unwrap();
    assert_ne!(rotated["secret"], json!(secret));
    assert_ne!(rotated["revision"], json!(revision));
    // A Session override gets its own secret, shown once in the update result.
    let session = c.groups.load(&group()).await.unwrap().unwrap().sessions["plain"].revision.clone();
    let updated = call(&c, &owner(), "group.update_session", json!({"session_id":"plain","expected_revision":session,"rule_overrides":{"hooks":[{"point":"read","service":"https://crm.test.example/read","on_unavailable":"native_only","timeout_ms":1000}]}}))
        .await
        .unwrap();
    assert_eq!(updated["hook_secrets"][0]["scope"], "session:plain");
    let rotated = call(&c, &owner(), "group.rotate_hook_secret", json!({"session_id":"plain","index":0}))
        .await
        .unwrap();
    assert_eq!(rotated["revision"].as_str().unwrap().len(), 36);
    assert_ne!(rotated["secret"], updated["hook_secrets"][0]["secret"]);
    let sessions = c.group_sessions(&actor(owner()), &group()).await.unwrap();
    assert!(!sessions.to_string().contains(rotated["secret"].as_str().unwrap()));
}

fn denied_reason(result: Result<Value>) -> String {
    match result {
        Err(kRPC::RPCErrors::NoPermission(reason)) | Err(kRPC::RPCErrors::ParseRequestError(reason)) => reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn member_state(g: &GroupState, d: &DID) -> Option<MemberStatus> {
    g.members.get(&d.to_string()).map(|m| m.state)
}

/// Every file of the test database, as bytes: nothing of it may hold a passphrase.
fn database_bytes(dir: &std::path::Path) -> Vec<u8> {
    let mut out = vec![];
    for entry in std::fs::read_dir(dir).unwrap() {
        out.extend(std::fs::read(entry.unwrap().path()).unwrap_or_default());
    }
    out
}

#[tokio::test]
async fn a_default_group_admits_only_whom_its_admins_invite() {
    let (c, _tmp, _) = center().await;
    create(&c, json!({})).await;
    join(&c, &member()).await;
    assert_eq!(
        denied_reason(
            call(&c, &member(), "group.invite_member", json!({"member_did":guest()})).await
        ),
        "capability-denied"
    );
    assert_eq!(
        denied_reason(call(&c, &member(), "group.create_invite_link", json!({})).await),
        "capability-denied"
    );
    assert!(member_state(&c.groups.load(&group()).await.unwrap().unwrap(), &guest()).is_none());
    assert_eq!(
        denied_reason(call(&c, &guest(), "group.request_join", json!({})).await),
        "invite-required"
    );
    assert_eq!(
        denied_reason(
            call(&c, &guest(), "group.request_join", json!({"passphrase":"anything"})).await
        ),
        "invite-required"
    );
    assert!(member_state(&c.groups.load(&group()).await.unwrap().unwrap(), &guest()).is_none());
}

#[tokio::test]
async fn a_passphrase_group_admits_only_the_right_unexpired_passphrase() {
    let (c, tmp, _) = center().await;
    let secret = "reading club 7f3a";
    call(
        &c,
        &owner(),
        "group.create",
        json!({"idempotency_key":"create","configuration":{"membership":{"join_policy":"passphrase"}},
               "join_passphrase":{"passphrase":secret}}),
    )
    .await
    .unwrap();
    // A replay of the create with the same key answers the same, passphrase or not.
    call(
        &c,
        &owner(),
        "group.create",
        json!({"idempotency_key":"create","configuration":{"membership":{"join_policy":"passphrase"}},
               "join_passphrase":{"passphrase":secret}}),
    )
    .await
    .unwrap();
    let doc = call(&c, &guest(), "group.get_doc", json!({})).await.unwrap();
    assert_eq!(doc["doc"]["join_policy"], "passphrase");
    let g = c.groups.load(&group()).await.unwrap().unwrap();
    let stored = g.join_passphrase.clone().expect("the digest is kept");
    assert_eq!(stored.expires_at_ms, None);
    for public in [
        doc.to_string(),
        call(&c, &owner(), "group.get_config", json!({})).await.unwrap().to_string(),
    ] {
        assert!(!public.contains(secret));
        assert!(!public.contains(&stored.digest));
    }

    for (given, reason) in [
        (json!({}), "passphrase-required"),
        (json!({"passphrase":"   "}), "passphrase-required"),
        (json!({"passphrase":"reading club"}), "passphrase-mismatch"),
    ] {
        assert_eq!(denied_reason(call(&c, &guest(), "group.request_join", given).await), reason);
    }
    let set_expiry = |at: Option<u64>| {
        let c = &c;
        async move {
            let mut tx = c.groups.begin(&group()).await.unwrap();
            tx.state.join_passphrase.as_mut().unwrap().expires_at_ms = at;
            tx.commit().await.unwrap();
        }
    };
    set_expiry(Some(MessageCenter::now_ms() - 1)).await;
    assert_eq!(
        denied_reason(call(&c, &guest(), "group.request_join", json!({"passphrase":secret})).await),
        "passphrase-expired"
    );
    assert!(member_state(&c.groups.load(&group()).await.unwrap().unwrap(), &guest()).is_none());

    set_expiry(Some(MessageCenter::now_ms() + 60_000)).await;
    let joined = call(
        &c,
        &guest(),
        "group.request_join",
        json!({"passphrase":secret,"idempotency_key":"join-1"}),
    )
    .await
    .unwrap();
    assert_eq!(joined["state"], "active");
    // The same request again answers from the saved outcome.
    let again = call(
        &c,
        &guest(),
        "group.request_join",
        json!({"passphrase":secret,"idempotency_key":"join-1"}),
    )
    .await
    .unwrap();
    assert_eq!(again, joined);
    // Expiry closes the door to newcomers only.
    set_expiry(Some(MessageCenter::now_ms() - 1)).await;
    let g = c.groups.load(&group()).await.unwrap().unwrap();
    assert_eq!(member_state(&g, &guest()), Some(MemberStatus::Active));
    assert!(g.operations.values().all(|op| !op.request.to_string().contains(secret)));
    drop(g);
    // Nothing of the database holds the passphrase itself.
    let bytes = database_bytes(tmp.path());
    assert!(!bytes.windows(secret.len()).any(|w| w == secret.as_bytes()));
}

#[tokio::test]
async fn the_passphrase_policy_needs_a_passphrase_that_is_still_valid() {
    let (c, _tmp, _) = center().await;
    let create_with = |config: Value, passphrase: Option<Value>, key: &'static str| {
        let c = &c;
        async move {
            let mut p = json!({"idempotency_key":key,"configuration":config});
            if let Some(passphrase) = passphrase {
                p["join_passphrase"] = passphrase;
            }
            call(c, &owner(), "group.create", p).await
        }
    };
    let policy = json!({"membership":{"join_policy":"passphrase"}});
    assert_eq!(denied_reason(create_with(policy.clone(), None, "a").await), "passphrase-required");
    assert_eq!(
        denied_reason(create_with(policy.clone(), Some(json!({"passphrase":""})), "b").await),
        "passphrase-required"
    );
    assert_eq!(
        denied_reason(
            create_with(
                policy.clone(),
                Some(json!({"passphrase":"x","expires_at_ms":MessageCenter::now_ms() - 1})),
                "c"
            )
            .await
        ),
        "passphrase-already-expired"
    );
    assert_eq!(
        denied_reason(create_with(json!({}), Some(json!({"passphrase":"x"})), "d").await),
        "passphrase-requires-passphrase-policy"
    );
    assert!(c.groups.load(&group()).await.unwrap().is_none());
    let until = MessageCenter::now_ms() + 3_600_000;
    create_with(policy, Some(json!({"passphrase":"x","expires_at_ms":until})), "e")
        .await
        .unwrap();
    let g = c.groups.load(&group()).await.unwrap().unwrap();
    assert_eq!(g.join_passphrase.unwrap().expires_at_ms, Some(until));

    // Switching an existing group to the policy without a passphrase is refused.
    let (c, _tmp2, _) = center().await;
    create(&c, json!({})).await;
    let revision = call(&c, &owner(), "group.get_config", json!({})).await.unwrap()["revision"].clone();
    assert_eq!(
        denied_reason(
            call(
                &c,
                &owner(),
                "group.apply_config",
                json!({"expected_revision":revision,"idempotency_key":"p",
                       "patch":{"membership":{"join_policy":"passphrase"}}}),
            )
            .await
        ),
        "passphrase-required"
    );
}

#[tokio::test]
async fn a_chosen_short_id_names_the_group_and_is_checked_before_creation() {
    let (c, _tmp, _) = center().await;
    let check = |id: &'static str| {
        let c = &c;
        async move {
            c.group_rpc("group.check_id", json!({"group_id":id}), context(&owner()))
                .await
        }
    };
    let books = check("books").await.unwrap();
    assert_eq!(books["group_did"], json!(DID::new("web", "books.test.example")));
    assert_eq!(books["available"], true);
    for bad in ["Books", "-books", "读书会", ""] {
        assert!(matches!(
            c.group_rpc("group.check_id", json!({"group_id":bad}), context(&owner())).await,
            Err(kRPC::RPCErrors::ParseRequestError(reason)) if reason == "invalid-group-id"
        ));
    }
    let created = c
        .group_rpc(
            "group.create",
            json!({"idempotency_key":"k1","group_id":"books","profile":{"name":"reading-club"}}),
            context(&owner()),
        )
        .await
        .unwrap();
    assert_eq!(created["group_did"], books["group_did"]);
    assert_eq!(check("books").await.unwrap()["available"], false);
    assert!(matches!(
        c.group_rpc(
            "group.create",
            json!({"idempotency_key":"k2","group_id":"books","profile":{"name":"other"}}),
            context(&owner()),
        )
        .await,
        Err(kRPC::RPCErrors::ParseRequestError(reason)) if reason == "group-did-already-used"
    ));
    assert!(matches!(
        c.group_rpc(
            "group.create",
            json!({"idempotency_key":"k3","group_id":"Bad Id"}),
            context(&owner()),
        )
        .await,
        Err(kRPC::RPCErrors::ParseRequestError(reason)) if reason == "invalid-group-id"
    ));
    // Renaming keeps the DID: the document and a lookup by DID still find it.
    let did: DID = serde_json::from_value(created["group_did"].clone()).unwrap();
    let revision = c
        .group_rpc("group.get_config", json!({"group_did":did}), context(&owner()))
        .await
        .unwrap()["revision"]
        .clone();
    c.group_rpc(
        "group.apply_config",
        json!({"group_did":did,"expected_revision":revision,"idempotency_key":"rename",
               "patch":{"profile":{"name":"周末读书会"}}}),
        context(&owner()),
    )
    .await
    .unwrap();
    let doc = c
        .group_rpc("group.get_doc", json!({"group_did":did}), context(&guest()))
        .await
        .unwrap();
    assert_eq!(doc["doc"]["id"], json!(did));
    assert_eq!(doc["doc"]["profile"]["name"], "周末读书会");
    let found = c
        .contact_lookup(
            &guest(),
            buckyos_api::ContactLookupReq {
                input: did.to_string(),
                kinds: None,
                limit: None,
                contact_mgr_owner: Some(guest()),
            },
        )
        .await
        .unwrap();
    assert_eq!(found.candidates[0].did, did);
    assert_eq!(found.candidates[0].name.as_deref(), Some("周末读书会"));
}

#[tokio::test]
async fn joinable_groups_of_this_zone_are_found_by_part_of_their_name() {
    let (c, _tmp, _) = center().await;
    for (id, name, config, extra) in [
        ("reading-club", "Reading Club", json!({"membership":{"join_policy":"open"}}), json!(null)),
        ("reading-circle", "Reading Circle", json!({"membership":{"join_policy":"passphrase"}}), json!({"passphrase":"p"})),
        ("reading-room", "Reading Room", json!({}), json!(null)),
    ] {
        let mut p = json!({"idempotency_key":id,"group_id":id,"profile":{"name":name},"configuration":config});
        if !extra.is_null() {
            p["join_passphrase"] = extra;
        }
        c.group_rpc("group.create", p, context(&owner())).await.unwrap();
    }
    let lookup = |input: &'static str, kinds: Option<Vec<buckyos_api::LookupKind>>| {
        let c = &c;
        async move {
            c.contact_lookup(
                &guest(),
                buckyos_api::ContactLookupReq {
                    input: input.into(),
                    kinds,
                    limit: None,
                    contact_mgr_owner: Some(guest()),
                },
            )
            .await
            .unwrap()
        }
    };
    let found = lookup("readi", Some(vec![buckyos_api::LookupKind::Group])).await;
    let dids: Vec<String> = found.candidates.iter().map(|c| c.did.to_string()).collect();
    // The invite-only room stays out of a stranger's search.
    assert_eq!(dids.len(), 2, "{dids:?}");
    assert!(dids.contains(&"did:web:reading-club.test.example".to_string()));
    assert!(dids.contains(&"did:web:reading-circle.test.example".to_string()));
    let circle = found
        .candidates
        .iter()
        .find(|c| c.name.as_deref() == Some("Reading Circle"))
        .unwrap();
    assert_eq!(
        circle.group.as_ref().unwrap().join_policy.as_deref(),
        Some("passphrase")
    );
    assert!(lookup("Circle", None).await.candidates.iter().any(|c| c.did == circle.did));
    // Once in, the group is the owner's relation, not a Zone suggestion.
    c.group_rpc(
        "group.request_join",
        json!({"group_did":"did:web:reading-club.test.example"}),
        context(&guest()),
    )
    .await
    .unwrap();
    let again = lookup("reading", Some(vec![buckyos_api::LookupKind::Group])).await;
    let club = again
        .candidates
        .iter()
        .find(|c| c.did.to_string() == "did:web:reading-club.test.example")
        .unwrap();
    assert_eq!(club.section, buckyos_api::LookupSection::Relation);
    assert!(lookup("zzz qq", Some(vec![buckyos_api::LookupKind::Group]))
        .await
        .candidates
        .is_empty());
}
