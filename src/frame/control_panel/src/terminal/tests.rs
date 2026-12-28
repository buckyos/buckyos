use super::*;
use crate::agent_mgr::tests::MemoryKv;
use buckyos_api::terminal_layout::{Layout, MAX_OPERATIONS};
use buckyos_kit::KVAction;
use uuid::Uuid;

fn id() -> String {
    Uuid::new_v4().to_string()
}

fn owner() -> RpcAuthPrincipal {
    RpcAuthPrincipal {
        username: "alice".into(),
        owner_user_id: "alice".into(),
        owner_did: "did:bns:alice".into(),
        is_user_session: true,
        is_control_panel_session: true,
        authenticated_app_id: "system:control-panel".into(),
        principal_kind: TokenPrincipalKind::User,
        user_type: UserType::Admin,
        agent_permission_mode: None,
        session: Default::default(),
    }
}

fn remote_device() -> Device {
    Device {
        kind: "remote".into(),
        name: "dev-box".into(),
        device_id: "device-1".into(),
        binding: "device-1-grant-1".into(),
        os: "linux".into(),
        reason: None,
    }
}

fn unavailable() -> Device {
    Device {
        kind: "local".into(),
        name: "OOD1".into(),
        device_id: "ood1".into(),
        binding: String::new(),
        os: "windows".into(),
        reason: Some("unavailable".into()),
    }
}

fn key() -> String {
    format!("{PREFIX}{}", "a".repeat(64))
}

async fn put(kv: &MemoryKv, key: &str, raw: &str) {
    kv.exec_tx(
        HashMap::from([(key.into(), KVAction::Update(raw.into()))]),
        None,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn only_an_active_owner_in_the_desktop_session_can_use_the_terminal() {
    let kv = MemoryKv::default();
    put(&kv, ZONE_OWNER_USER_ID_KEY, "\"alice\"").await;
    let alice = owner();
    assert!(authorize(&kv, &alice).await.is_ok());
    let mut admin = alice.clone();
    admin.username = "other".into();
    admin.owner_user_id = "other".into();
    let mut app = alice.clone();
    app.is_control_panel_session = false;
    let mut agent = alice.clone();
    agent.principal_kind = TokenPrincipalKind::Agent;
    let mut limited = alice.clone();
    limited.session.ceiling.restricted = true;
    for other in [admin, app, agent, limited] {
        assert_eq!(authorize(&kv, &other).await, Err("forbidden"));
    }
    put(&kv, ZONE_OWNER_USER_ID_KEY, "\"other\"").await;
    assert_eq!(authorize(&kv, &alice).await, Err("forbidden"));
}

#[test]
fn leases_are_per_tab_and_takeover_fences_input_resize_and_termination() {
    let mut room = Room::default();
    let old = json!(room.lease("tab", "one", false).unwrap());
    assert!(room.lease("tab", "two", false).is_none());
    assert!(room.control("tab", "one", &old).is_ok());
    assert!(room.control("tab", "two", &old).is_err());
    assert!(room.control("other", "one", &old).is_err());
    let new = json!(room.lease("tab", "two", true).unwrap());
    assert!(room.control("tab", "one", &old).is_err());
    room.detach("one");
    assert!(room.control("tab", "two", &new).is_ok());
    room.detach("two");
    assert_ne!(json!(room.lease("tab", "two", false)), new);
    assert!(room.control("tab", "two", &new).is_err());
}

#[tokio::test]
async fn layout_is_durable_remote_only_and_does_not_recreate_closed_tabs() {
    let kv = MemoryKv::default();
    let key = key();
    let store = Store { kv: &kv, key: &key };
    let mut room = Room::default();
    room.load(&store, false).await.unwrap();
    let (a, b) = (id(), id());
    room.add(&store, &a, remote_device(), false).await.unwrap();
    room.add(&store, &b, remote_device(), false).await.unwrap();
    let version = room.layout.revision;
    room.add(&store, &a, remote_device(), false).await.unwrap();
    assert_eq!(room.layout.revision, version);
    room.edit(&store, "terminal.rename", &b, &json!({"title":"项目"}))
        .await
        .unwrap();
    room.edit(&store, "terminal.reorder", "", &json!({"ids":[b,a]}))
        .await
        .unwrap();
    room.edit(&store, "terminal.select", &a, &Value::Null)
        .await
        .unwrap();
    let mut fresh = Room::default();
    fresh.load(&store, false).await.unwrap();
    fresh
        .open(&store, || {
            panic!("a remote-only layout must stay remote-only")
        })
        .await
        .unwrap();
    assert_eq!(fresh.view(), room.view());
    assert_eq!(fresh.view()["tabs"][0]["title"], "项目");
    assert_eq!(fresh.view()["selected"], a);
    assert!(!fresh.view().to_string().contains("grant"));
    assert!(fresh.layout.tabs.iter().all(|t| t.kind == Kind::Remote));
    fresh.close(&store, &a, "one", &Value::Null).await.unwrap();
    assert_eq!(fresh.view()["selected"], b);
    fresh.close(&store, &b, "one", &Value::Null).await.unwrap();
    assert!(fresh.layout.tabs.is_empty());
    assert!(fresh.add(&store, &b, remote_device(), false).await.is_err());
    let err = room
        .edit(&store, "terminal.rename", &a, &json!({"title":"stale"}))
        .await;
    assert_eq!(err, Err("conflict"));
    room.load(&store, false).await.unwrap();
    assert!(room.layout.tabs.is_empty());
    assert!(room.layout.selected.is_none());
    room.open(&store, unavailable).await.unwrap();
    room.open(&store, || panic!("opening twice must not create twice"))
        .await
        .unwrap();
    assert_eq!(room.layout.tabs.len(), 1);
    assert!(room.layout.tabs[0].kind == Kind::Local);
}

#[tokio::test]
async fn a_failed_read_never_turns_into_a_blank_layout_or_a_new_process() {
    let kv = MemoryKv::default();
    let key = key();
    let store = Store { kv: &kv, key: &key };
    let mut room = Room::default();
    let valid = Layout::default();
    for raw in [
        "null",
        "{}",
        "broken",
        &serde_json::to_string(&Layout {
            schema_version: 2,
            ..valid.clone()
        })
        .unwrap(),
    ] {
        put(&kv, &key, raw).await;
        assert_eq!(room.load(&store, true).await, Err("storage"));
        assert_eq!(
            room.add(&store, &id(), unavailable(), false).await,
            Err("storage")
        );
        assert_eq!(kv.get(&key).await.unwrap().unwrap().0, raw);
    }
    put(&kv, &key, &serde_json::to_string(&valid).unwrap()).await;
    room.load(&store, true).await.unwrap();
    let first = id();
    room.add(&store, &first, unavailable(), false)
        .await
        .unwrap();
    room.add(&store, &first, unavailable(), true).await.unwrap();
    assert_eq!(room.layout.tabs.len(), 1);
    assert!(matches!(
        room.tab(&first).unwrap().status,
        Status::Failed(_)
    ));
    assert!(room.local(&first).is_none());
    assert_eq!(room.view()["selected"], first);
}

#[tokio::test]
async fn reserve_before_dispatch_keep_only_references_and_never_reopen_revoked_grants() {
    let kv = MemoryKv::default();
    let key = key();
    let store = Store { kv: &kv, key: &key };
    let first = id();
    let mut room = Room::default();
    room.add(&store, &first, remote_device(), false)
        .await
        .unwrap();
    let mut latest = String::new();
    for _ in 0..MAX_OPERATIONS + 2 {
        latest = id();
        assert!(room.reserve(&store, &first, &latest).await.unwrap());
        assert!(!room.reserve(&store, &first, &latest).await.unwrap());
        assert_eq!(room.reserve(&store, &first, &id()).await, Err("busy"));
        room.sending.remove(&first);
        assert_eq!(room.reserve(&store, &first, &id()).await, Err("busy"));
        room.settled.insert(first.clone(), latest.clone());
    }
    let mut fresh = Room::default();
    fresh.load(&store, true).await.unwrap();
    let operations = &fresh.tab(&first).unwrap().operations;
    assert_eq!(operations.len(), MAX_OPERATIONS);
    assert_eq!(operations.last(), Some(&latest));
    assert!(!fresh.reserve(&store, &first, &latest).await.unwrap());
    assert_ne!(
        operation_id(&key, &first, &latest),
        operation_id("another", &first, &latest)
    );
    fresh.block(&store, &first, "reissued").await.unwrap();
    room.load(&store, true).await.unwrap();
    assert!(room.reserve(&store, &first, &id()).await.is_err());
    assert!(matches!(
        room.tab(&first).unwrap().status,
        Status::Blocked(_)
    ));
    assert!(!blocked("offline"));
    assert!(blocked("read_only"));
}
