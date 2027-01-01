use crate::msg_box_db::MsgBoxDbMgr;
use crate::msg_center::MessageCenter;
use crate::notify::NotifyTasks;
use crate::notify_apps::InstalledApp;
use crate::owner_session::{serve_with_request_identity, SessionTokenVerifier, ZoneAgentInfo};
use async_trait::async_trait;
use buckyos_api::*;
use jsonwebtoken::{DecodingKey, EncodingKey};
use kRPC::{RPCContext, RPCErrors, RPCSessionToken, RPCSessionTokenType};
use name_lib::DID;
use ndn_lib::{MsgContent, MsgContentFormat, MsgObjKind, MsgObject, NamedObject};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tempfile::{tempdir, TempDir};

const TEST_PRIVATE_KEY: &str = r#"-----BEGIN PRIVATE KEY-----
MC4CAQAwBQYDK2VwBCIEIJBRONAzbwpIOwm0ugIQNyZJrDXxZF7HoPWAZesMedOr
-----END PRIVATE KEY-----"#;
const TEST_PUBLIC_X: &str = "T4Quc1L6Ogu4N2tTKOvneV1yYnBcmhP89B_RsuFsJZ8";

static SEQ: AtomicU64 = AtomicU64::new(1_000_000);

fn next_ms() -> u64 {
    SEQ.fetch_add(10, Ordering::SeqCst)
}

fn alice() -> DID {
    DID::new("bns", "alice")
}

fn bob() -> DID {
    DID::new("bns", "bob")
}

fn jarvis() -> DID {
    DID::new("web", "jarvis.test.buckyos.io")
}

fn zone() -> DID {
    DID::new("web", "test.buckyos.io")
}

struct Verifier {
    key: DecodingKey,
}

#[async_trait]
impl SessionTokenVerifier for Verifier {
    async fn authorize(&self, _token: &str, _resource: &str, _action: &str) -> Result<(), RPCErrors> {
        Ok(())
    }

    async fn verify(&self, token: &str) -> Result<RPCSessionToken, RPCErrors> {
        let mut parsed = RPCSessionToken::from_string(token)?;
        parsed.verify_by_key(&self.key)?;
        Ok(parsed)
    }

    async fn resolve_user_did(&self, user_id: &str) -> Result<DID, RPCErrors> {
        match user_id {
            "alice" => Ok(alice()),
            "bob" => Ok(bob()),
            _ => Err(RPCErrors::KeyNotExist(format!("users/{user_id}/profile"))),
        }
    }

    async fn zone_agent(&self, did: &DID) -> Result<Option<ZoneAgentInfo>, RPCErrors> {
        Ok((did == &jarvis()).then(|| ZoneAgentInfo {
            owner: alice(),
            allow_group: false,
        }))
    }

    async fn installed_app(&self, id: &AppInstanceId) -> Result<Option<InstalledApp>, RPCErrors> {
        Ok((id.app_id().as_str() != "gone.example.com").then(|| installed(id)))
    }

    async fn installed_apps(&self, user_id: &str) -> Result<Vec<InstalledApp>, RPCErrors> {
        Ok(match user_id {
            "alice" => ["notes", "silent", "unapproved"]
                .iter()
                .map(|app| installed(&format!("{app}@alice").parse().unwrap()))
                .collect(),
            _ => Vec::new(),
        })
    }
}

/// `silent…` does not declare notifications, `unapproved…` was installed
/// without them.
fn installed(id: &AppInstanceId) -> InstalledApp {
    let app = id.app_id().as_str();
    InstalledApp {
        app_instance_id: id.clone(),
        show_name: app.to_string(),
        app_icon_url: None,
        declared: !app.starts_with("silent"),
        approved: !app.starts_with("silent") && !app.starts_with("unapproved"),
    }
}

fn token(sub: &str, kind: TokenPrincipalKind, target: AuthTarget) -> RPCContext {
    let now = buckyos_kit::buckyos_get_unix_timestamp();
    token_expiring_at(sub, kind, target, now + 3600)
}

fn token_expiring_at(
    sub: &str,
    kind: TokenPrincipalKind,
    target: AuthTarget,
    exp: u64,
) -> RPCContext {
    let mut token = RPCSessionToken {
        token_type: RPCSessionTokenType::JWT,
        token: None,
        aud: None,
        exp: Some(exp),
        iss: Some(VERIFY_HUB_UNIQUE_ID.to_string()),
        jti: None,
        sub: Some(sub.to_string()),
        appid: None,
        sudo: false,
        extra: HashMap::new(),
    };
    bind_token_principal_kind(&mut token, kind);
    bind_token_target(&mut token, &target, TokenUse::Session).unwrap();
    RPCContext {
        token: Some(
            token
                .generate_jwt(None, &EncodingKey::from_ed_pem(TEST_PRIVATE_KEY.as_bytes()).unwrap())
                .unwrap(),
        ),
        ..Default::default()
    }
}

fn app_ctx(app: &str, user: &str) -> RPCContext {
    token(
        user,
        TokenPrincipalKind::App,
        AuthTarget::app(format!("{app}@{user}").parse().unwrap()),
    )
}

fn agent_ctx() -> RPCContext {
    app_ctx("jarvis.test.buckyos.io", "alice")
}

/// A user in the pages of an App.
fn user_in_app(app: &str, owner: &str, user: &str) -> RPCContext {
    token(
        user,
        TokenPrincipalKind::User,
        AuthTarget::app(format!("{app}@{owner}").parse().unwrap()),
    )
}

fn user_ctx(user: &str) -> RPCContext {
    token(
        user,
        TokenPrincipalKind::User,
        AuthTarget::system(SystemServiceId::parse("control-panel").unwrap()),
    )
}

fn system_ctx() -> RPCContext {
    token(
        "ood1",
        TokenPrincipalKind::System,
        AuthTarget::system(SystemServiceId::parse("aiworkspace").unwrap()),
    )
}

fn in_process() -> RPCContext {
    RPCContext::default()
}

/// HumanSet tasks in memory.
#[derive(Default)]
struct FakeTasks {
    tasks: Mutex<HashMap<String, Task>>,
    grants: Mutex<Vec<(String, TaskAclGrantSpec)>>,
}

impl FakeTasks {
    fn answer(&self, task_id: &str, answer: NotifyAnswer) {
        let mut tasks = self.tasks.lock().unwrap();
        let task = tasks.get_mut(task_id).unwrap();
        task.result = Some(answer.to_task_result("alice", 1));
        task.outcome = Some(TaskOutcome::Succeeded);
        task.phase = TaskPhase::Terminal;
        task.completed_at = Some(5);
        task.completed_by = Some(ActorRef::new("alice", "system:control-panel"));
        task.revision += 1;
    }

    fn count(&self) -> usize {
        self.tasks.lock().unwrap().len()
    }
}

#[async_trait]
impl NotifyTasks for FakeTasks {
    async fn create(&self, req: CreateTaskReq) -> Result<Task, RPCErrors> {
        let mut tasks = self.tasks.lock().unwrap();
        if let Some(t) = tasks.values().find(|t| t.idempotency_key == req.idempotency_key) {
            assert_eq!(t.input, req.input, "an idempotent replay carries the same input");
            return Ok(t.clone());
        }
        let task_id = format!("t-{}", tasks.len() + 1);
        let CreateTaskExecutor::HumanSet { assignees } = req.executor else {
            panic!("notify tasks are human tasks");
        };
        let task = Task {
            task_id: task_id.clone(),
            name: req.name,
            parent_id: None,
            root_id: task_id.clone(),
            child_control_policy: ChildControlPolicy::default(),
            schema_id: req.schema_id,
            schema_version: 1,
            input: req.input,
            input_digest: String::new(),
            creator: ActorRef::new("ood1", "system:msg-center"),
            storage_domain: req.storage_domain.unwrap_or_default(),
            idempotency_key: req.idempotency_key,
            origin_ref: None,
            retry_of: None,
            supersedes: None,
            executor: TaskExecutor::HumanSet,
            runner_epoch: 0,
            assignees: Some(assignees),
            phase: TaskPhase::Waiting,
            wait_reason: Some(TaskWaitReason::new(TaskWaitReasonKind::HumanInput)),
            pending_control: None,
            control_profile: TaskControlProfile::baseline(0),
            progress: None,
            message: req.message,
            outcome: None,
            result: None,
            error: None,
            completed_by: None,
            policy_preset: TASK_POLICY_PRESET_COLLABORATIVE_TREE_V1.into(),
            permission_boundary: false,
            revision: 1,
            data_scope: None,
            created_at: 0,
            updated_at: 0,
            completed_at: None,
            archived_at: None,
        };
        tasks.insert(task_id, task.clone());
        Ok(task)
    }

    async fn grant(&self, task_id: &str, grants: Vec<TaskAclGrantSpec>) -> Result<(), RPCErrors> {
        let mut all = self.grants.lock().unwrap();
        all.extend(grants.into_iter().map(|g| (task_id.to_string(), g)));
        Ok(())
    }

    async fn get(&self, task_id: &str) -> Result<Task, RPCErrors> {
        self.tasks
            .lock()
            .unwrap()
            .get(task_id)
            .cloned()
            .ok_or_else(|| task_mgr_error(TASK_ERR_NOT_FOUND, task_id))
    }

    async fn cancel(&self, task_id: &str, _request_id: &str) -> Result<(), RPCErrors> {
        let mut tasks = self.tasks.lock().unwrap();
        let task = tasks.get_mut(task_id).unwrap();
        if !task.phase.is_terminal() {
            task.phase = TaskPhase::Terminal;
            task.outcome = Some(TaskOutcome::Canceled);
            task.completed_at = Some(9);
            task.revision += 1;
        }
        Ok(())
    }
}

struct Env {
    center: MessageCenter,
    tasks: Arc<FakeTasks>,
    _tmp: TempDir,
}

async fn env() -> Env {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("msg-center.db");
    let conn = format!("sqlite:///{}?mode=rwc", path.to_string_lossy().replace('\\', "/"));
    let db = MsgBoxDbMgr::open_default_sqlite(&conn).await.unwrap();
    let center = MessageCenter::open_with_db(db).await.unwrap();
    center.set_token_verifier(Arc::new(Verifier {
        key: DecodingKey::from_ed_components(TEST_PUBLIC_X).unwrap(),
    }));
    let tasks = Arc::new(FakeTasks::default());
    center.set_notify_tasks(tasks.clone());
    center.set_notify_identity(zone(), Some("test.buckyos.io".into()));
    center.set_message_hub_did(DID::new("web", "hub.test.buckyos.io"));
    center.register_local_recipients([alice(), bob(), jarvis()]);
    Env {
        center,
        tasks,
        _tmp: tmp,
    }
}

async fn call<T: serde::de::DeserializeOwned>(
    center: &MessageCenter,
    method: &str,
    params: Value,
    ctx: RPCContext,
) -> Result<T, RPCErrors> {
    let value = center.handle_notify(method, params, ctx).await?;
    Ok(serde_json::from_value(value).unwrap())
}

async fn send(center: &MessageCenter, req: NotifySendReq, ctx: RPCContext) -> Result<NotifyView, RPCErrors> {
    call(center, METHOD_NOTIFY_SEND, serde_json::to_value(req).unwrap(), ctx).await
}

async fn get(center: &MessageCenter, id: &str, ctx: RPCContext) -> Result<NotifyView, RPCErrors> {
    call(center, METHOD_NOTIFY_GET, json!({"notify_id": id}), ctx).await
}

async fn record(center: &MessageCenter, owner: &DID, record_id: &str) -> MailboxRecord {
    center
        .msg_box_db
        .get_record(owner, record_id)
        .await
        .unwrap()
        .unwrap()
}

async fn session_records(center: &MessageCenter, owner: &DID, session: &str) -> Vec<MailboxRecord> {
    center
        .msg_box_db
        .list_visible_session_records(owner, session, 100, None, None, true, None)
        .await
        .unwrap()
}

/// The user writes to the Agent in conversation `to_session` (`from` is
/// the user or a tunnel endpoint speaking for the user).
async fn user_says(center: &MessageCenter, from: &DID, to_session: &str, at: u64) {
    center
        .handle_grant_temporary_access(vec![alice()], "chat".into(), 3600, Some(jarvis()), in_process())
        .await
        .unwrap();
    let msg = MsgObject {
        from: from.clone(),
        to: vec![jarvis()],
        to_session: Some(to_session.to_string()),
        kind: MsgObjKind::Chat,
        created_at_ms: at,
        content: MsgContent {
            format: Some(MsgContentFormat::TextPlain),
            content: format!("hi in {to_session}"),
            ..Default::default()
        },
        ..Default::default()
    };
    let ingress = IngressContext {
        context_id: Some("chat".into()),
        extra: (from != &alice()).then(|| json!({"principal_did": alice().to_string()})),
        ..Default::default()
    };
    let key = msg.gen_obj_id().0.to_string();
    let r = center
        .handle_dispatch(msg, Some(ingress), Some(key), in_process())
        .await
        .unwrap();
    assert_eq!(r.delivered_recipients, vec![jarvis()]);
}

fn work_question(key: &str, level: NotifyLevel) -> NotifySendReq {
    let mut req = NotifySendReq::input(
        "alice",
        "Which database?",
        "The migration needs a target.",
        vec![
            HumanPromptOption::new("pg", "Postgres"),
            HumanPromptOption::new("sqlite", "SQLite"),
        ],
        true,
        key,
    );
    req.level = Some(level);
    req.source = Some(NotifySource {
        session_id: Some("work-1".into()),
        turn: Some(3),
        call_id: Some("call-9".into()),
        operation: Some("migrate the notes app".into()),
        conversation: Some(NotifyConversation {
            to: alice().to_string(),
            to_session: Some("chat-a".into()),
        }),
        ..Default::default()
    });
    req
}

#[tokio::test]
async fn an_app_notice_is_one_record_in_the_app_session_and_replays_once() {
    let env = env().await;
    let c = &env.center;
    let mut req = NotifySendReq::notice("alice", "Backup done", "Last night's backup finished.", "backup:1");
    req.source = Some(NotifySource {
        app_id: Some("forged".into()),
        agent_did: Some(jarvis().to_string()),
        link: Some("https://notes.test.buckyos.io/backup".into()),
        ..Default::default()
    });
    let view = send(c, req.clone(), app_ctx("notes", "alice")).await.unwrap();
    assert!(view.notify_id.starts_with("nt-"));
    assert_eq!(view.url, format!("https://test.buckyos.io/messagehub?notify={}", view.notify_id));
    assert_eq!(view.category, NotifyCategory::App);
    assert_eq!(view.kind, NotifyKind::Notice);
    assert_eq!(view.status, NotifyStatus::Open);
    assert_eq!(view.source.app_id.as_deref(), Some("notes"));
    assert_eq!(view.source.agent_did, None, "the source is the caller, not what it claims");
    assert!(view.task_id.is_none());
    assert!(view.deliveries.is_empty());
    assert_eq!(env.tasks.count(), 0, "a notice has no task");

    let home = view.home.clone().unwrap();
    assert_eq!(home.session_id, "sysnotify:app");
    assert_eq!(home.from, zone().to_string());
    let rec = record(c, &alice(), &home.record_id).await;
    assert_eq!(rec.box_kind, MailboxKind::Inbox, "never the request box");
    assert_eq!(rec.state, RecipientState::Unread);
    assert_eq!(rec.msg_kind, MsgObjKind::Notify);
    let msg = c
        .get_message_internal(rec.msg_id.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(msg.content.content.ends_with(&format!("Open: {}", view.url)));
    let data = notify_message_data(&msg).unwrap();
    assert!(data.home);
    assert_eq!(data.notify_id, view.notify_id);
    let mut row = c.notifies.get(&view.notify_id).await.unwrap().unwrap();
    assert_eq!(row.locale, "en");
    row.locale = "zh-CN".into();
    assert!(MessageCenter::notify_text(&row).ends_with(&format!("处理：{}", view.url)));

    let session = c
        .msg_box_db
        .get_owner_session(&alice(), "sysnotify:app")
        .await
        .unwrap()
        .unwrap();
    assert!(session.registered);
    assert_eq!(session.peer_did, Some(zone()));
    assert_eq!(session.title.as_deref(), Some("App notifications"));
    let sessions = c
        .list_sessions_scoped(alice(), None, None, None, None, None, Some(SessionListOrder::Activity))
        .await
        .unwrap();
    let app = sessions.items.iter().find(|s| s.session_id == "sysnotify:app").unwrap();
    assert_eq!(app.unread_count, 1);
    assert!(app.last_activity_ms > 0, "a notification is session activity");

    let again = send(c, req, app_ctx("notes", "alice")).await.unwrap();
    assert_eq!(again.notify_id, view.notify_id);
    assert_eq!(session_records(c, &alice(), "sysnotify:app").await.len(), 1);
}

#[tokio::test]
async fn categories_and_permissions_follow_the_caller() {
    let env = env().await;
    let c = &env.center;
    let mut todo = NotifySendReq::notice("alice", "Review", "", "t1");
    todo.category = Some(NotifyCategory::Todo);
    assert!(matches!(
        send(c, todo.clone(), app_ctx("notes", "alice")).await,
        Err(RPCErrors::NoPermission(_))
    ));
    let v = send(c, todo, system_ctx()).await.unwrap();
    assert_eq!(v.category, NotifyCategory::Todo);
    assert_eq!(v.home.unwrap().session_id, "sysnotify:todo");

    let a = send(c, NotifySendReq::notice("alice", "From jarvis", "", "a1"), agent_ctx())
        .await
        .unwrap();
    assert_eq!(a.category, NotifyCategory::Agent);
    assert_eq!(a.source.agent_did, Some(jarvis().to_string()));
    assert_eq!(a.home.unwrap().session_id, "sysnotify:agent");

    assert!(matches!(
        send(c, NotifySendReq::notice("bob", "Hi bob", "", "b1"), app_ctx("notes", "alice")).await,
        Err(RPCErrors::NoPermission(_))
    ));
    let to_bob = send(c, NotifySendReq::notice("bob", "Hi bob", "", "b1"), system_ctx())
        .await
        .unwrap();
    assert!(get(c, &to_bob.notify_id, user_ctx("alice")).await.is_err());
    assert!(get(c, &to_bob.notify_id, user_ctx("bob")).await.is_ok());
    assert!(get(c, &a.notify_id, user_ctx("alice")).await.is_ok());
    let alice_list: NotifyListResult =
        call(c, METHOD_NOTIFY_LIST, json!({}), user_ctx("alice")).await.unwrap();
    assert_eq!(alice_list.items.len(), 2);
    assert!(alice_list.items.iter().all(|v| v.to_user == "alice"));
    let bob_list: NotifyListResult = call(c, METHOD_NOTIFY_LIST, json!({}), user_ctx("bob")).await.unwrap();
    assert_eq!(bob_list.items.len(), 1);
    let by_agent: NotifyListResult = call(
        c,
        METHOD_NOTIFY_LIST,
        json!({"agent_did": jarvis().to_string()}),
        agent_ctx(),
    )
    .await
    .unwrap();
    assert_eq!(by_agent.items.len(), 1);
    assert!(call::<NotifyListResult>(c, METHOD_NOTIFY_LIST, json!({"to_user": "bob"}), user_ctx("alice"))
        .await
        .is_err());
    // Only the sender cancels.
    assert!(matches!(
        call::<NotifyView>(c, METHOD_NOTIFY_CANCEL, json!({"notify_id": a.notify_id}), app_ctx("notes", "alice")).await,
        Err(RPCErrors::NoPermission(_))
    ));
}

#[tokio::test]
async fn levels_decide_copies_and_where_unread_lands() {
    let env = env().await;
    let c = &env.center;
    // No conversation yet: it starts the default one.
    let lonely = send(c, work_question("q0", NotifyLevel::Normal), agent_ctx()).await.unwrap();
    assert_eq!(lonely.deliveries.len(), 1);
    assert!(lonely.deliveries[0].ok);
    let default = lonely.deliveries[0].session_id.clone();
    assert!(session_records(c, &jarvis(), &default).await.iter().any(|r| r.msg_kind == MsgObjKind::Event));
    let home = lonely.home.unwrap();
    assert_eq!(
        record(c, &alice(), &home.record_id).await.state,
        RecipientState::Read,
        "unread lands on the copy"
    );

    user_says(c, &alice(), "chat-a", next_ms()).await;
    user_says(c, &alice(), "chat-b", next_ms()).await;
    let tg = DID::new("msgtunnel", "777.user.tg-main");
    c.register_tunnel("tg-main".into(), DID::new("bns", "tg-box"), "telegram".into())
        .unwrap();
    user_says(c, &tg, "tg:jarvis-bot:777", next_ms()).await;
    let conversations = c.agent_conversations(&jarvis(), &alice()).await.unwrap();
    assert_eq!(conversations.len(), 3);
    assert_eq!(conversations[0].platform, "telegram");
    assert_eq!(conversations[0].to, tg.to_string());

    let quiet = send(c, work_question("q1", NotifyLevel::Quiet), agent_ctx()).await.unwrap();
    assert!(quiet.deliveries.is_empty());
    assert_eq!(
        record(c, &alice(), &quiet.home.unwrap().record_id).await.state,
        RecipientState::Read
    );

    let normal = send(c, work_question("q2", NotifyLevel::Normal), agent_ctx()).await.unwrap();
    assert_eq!(normal.deliveries.len(), 1);
    assert_eq!(normal.deliveries[0].session_id, "chat-a", "the source conversation");
    assert!(normal.deliveries[0].ok);
    assert_eq!(
        record(c, &alice(), &normal.home.unwrap().record_id).await.state,
        RecipientState::Read,
        "unread lands on the copy"
    );

    let timely = send(c, work_question("q3", NotifyLevel::Timely), agent_ctx()).await.unwrap();
    let sessions: Vec<&str> = timely.deliveries.iter().map(|d| d.session_id.as_str()).collect();
    assert_eq!(sessions, vec!["chat-a", default.as_str()], "not the most recent conversation");

    let urgent = send(c, work_question("q4", NotifyLevel::Urgent), agent_ctx()).await.unwrap();
    let mut sessions: Vec<&str> = urgent.deliveries.iter().map(|d| d.session_id.as_str()).collect();
    sessions.sort();
    let mut all = vec!["chat-a", "chat-b", "tg:jarvis-bot:777", default.as_str()];
    all.sort();
    assert_eq!(sessions, all, "every conversation and the default");
    assert_eq!(
        record(c, &alice(), &urgent.home.unwrap().record_id).await.state,
        RecipientState::Unread
    );

    // The Telegram copy is plain text with the link, through the tunnel.
    let taken = c
        .handle_get_next_delivery(DID::new("bns", "tg-box"), Some(true), Some(false), in_process())
        .await
        .unwrap()
        .unwrap();
    let msg = c
        .get_message_internal(taken.record.envelope.msg_id.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(msg.content.content.contains("Postgres / SQLite"));
    assert!(msg.content.content.contains("/messagehub?notify=nt-"));
    assert_eq!(msg.from, jarvis());

    // Every copy leaves an observation record in the Agent's own INBOX.
    let obs = session_records(c, &jarvis(), "chat-a").await;
    let delivered: Vec<NotifyDeliveredData> = {
        let mut out = vec![];
        for r in obs.iter().filter(|r| r.msg_kind == MsgObjKind::Event) {
            assert_eq!(r.from, jarvis());
            assert_eq!(r.state, RecipientState::Unread);
            let m = c.get_message_internal(r.msg_id.clone()).await.unwrap().unwrap();
            assert_eq!(m.to_session.as_deref(), Some("chat-a"));
            out.push(machine_data(&m, NOTIFY_DELIVERED_INTENT).unwrap());
        }
        out
    };
    assert_eq!(delivered.len(), 3, "normal, timely and urgent reached chat-a");
    assert_eq!(delivered[0].reply_route.to, alice().to_string());
    assert_eq!(delivered[0].reply_route.to_session.as_deref(), Some("chat-a"));
    assert_eq!(delivered[0].options.len(), 2);
    let tg_obs = session_records(c, &jarvis(), "tg:jarvis-bot:777").await;
    assert_eq!(tg_obs.iter().filter(|r| r.msg_kind == MsgObjKind::Event).count(), 1, "urgent");
}

#[tokio::test]
async fn notifications_follow_the_default_session() {
    let env = env().await;
    let c = &env.center;
    let tg = DID::new("msgtunnel", "777.user.tg-main");
    c.register_tunnel("tg-main".into(), DID::new("bns", "tg-box"), "telegram".into())
        .unwrap();
    user_says(c, &alice(), "chat-a", next_ms()).await;
    user_says(c, &tg, "tg:jarvis-bot:777", next_ms()).await;
    user_says(c, &alice(), "chat-b", next_ms()).await;
    let goal = |key: &str, level: NotifyLevel| {
        let mut req = work_question(key, level);
        req.source = Some(NotifySource { goal_id: Some("goal-1".into()), ..Default::default() });
        req
    };
    let copies = |view: &NotifyView| -> Vec<String> {
        assert!(view.deliveries.iter().all(|d| d.ok));
        view.deliveries.iter().map(|d| d.session_id.clone()).collect()
    };
    let list = |ctx: RPCContext| {
        c.handle_list_conversations(
            MsgCenterListConversationsReq { owner: alice(), peer_did: jarvis() },
            ctx,
        )
    };
    let set = |to: String, to_session: Option<&str>, ctx: RPCContext| {
        c.handle_set_default_session(
            MsgCenterSetDefaultSessionReq {
                owner: alice(),
                peer_did: jarvis(),
                to,
                to_session: to_session.map(str::to_string),
            },
            ctx,
        )
    };

    // Never set: the service picks one, and they follow it.
    let known = list(user_ctx("alice")).await.unwrap();
    assert_eq!(known.default, None);
    assert_eq!(
        known.conversations.iter().map(|x| x.session_id.as_str()).collect::<Vec<_>>(),
        ["chat-b", "tg:jarvis-bot:777", "chat-a"]
    );
    let v = send(c, goal("d0", NotifyLevel::Normal), agent_ctx()).await.unwrap();
    let picked = list(user_ctx("alice")).await.unwrap().default.unwrap().session_id;
    assert_eq!(copies(&v), [picked.clone()]);
    // A Goal does not speak for the chat it was created in.
    let of_chat = |key: &str| {
        let mut req = work_question(key, NotifyLevel::Normal);
        req.source.as_mut().unwrap().goal_id = Some("goal-2".into());
        req
    };
    let v = send(c, of_chat("d0-chat"), agent_ctx()).await.unwrap();
    assert_eq!(copies(&v), [picked.clone()]);
    let v = send(c, goal("d1", NotifyLevel::Timely), agent_ctx()).await.unwrap();
    assert_eq!(copies(&v), [picked.clone()]);

    // Only the owner sets it, and only to a conversation there is.
    assert!(set(tg.to_string(), Some("tg:jarvis-bot:777"), user_ctx("bob")).await.is_err());
    assert!(set(tg.to_string(), Some("tg:jarvis-bot:778"), user_ctx("alice")).await.is_err());
    assert!(set(alice().to_string(), Some("nowhere"), user_ctx("alice")).await.is_err());
    assert!(list(user_ctx("bob")).await.is_err());
    let default = set(tg.to_string(), Some("tg:jarvis-bot:777"), user_ctx("alice")).await.unwrap();
    assert_eq!((default.session_id.as_str(), default.platform.as_str()), ("tg:jarvis-bot:777", "telegram"));
    assert_eq!(list(user_ctx("alice")).await.unwrap().default, Some(default));

    let v = send(c, goal("d2", NotifyLevel::Normal), agent_ctx()).await.unwrap();
    assert_eq!(copies(&v), ["tg:jarvis-bot:777"]);
    let v = send(c, of_chat("d2-chat"), agent_ctx()).await.unwrap();
    assert_eq!(copies(&v), ["tg:jarvis-bot:777"]);
    assert_eq!(
        record(c, &alice(), &v.home.unwrap().record_id).await.state,
        RecipientState::Read,
        "unread lands on the copy"
    );
    let v = send(c, goal("d3", NotifyLevel::Timely), agent_ctx()).await.unwrap();
    assert_eq!(copies(&v), ["tg:jarvis-bot:777"]);
    let v = send(c, work_question("d4", NotifyLevel::Normal), agent_ctx()).await.unwrap();
    assert_eq!(copies(&v), ["chat-a"], "a source conversation keeps it");
    let v = send(c, work_question("d5", NotifyLevel::Timely), agent_ctx()).await.unwrap();
    assert_eq!(copies(&v), ["chat-a", "tg:jarvis-bot:777"]);
    let mut question = work_question("ask:run:tunnel", NotifyLevel::Timely);
    question.source.as_mut().unwrap().event_type = Some("agent.question".into());
    let view = send(c, question, agent_ctx()).await.unwrap();
    assert!(view.home.is_none());
    assert_eq!(copies(&view), ["chat-a", "tg:jarvis-bot:777"]);
    let anchor = view.question.unwrap();
    let delivery = &view.deliveries[1];
    let copy = c.get_message_internal(ObjIdOf(delivery.msg_id.as_ref().unwrap())).await.unwrap().unwrap();
    assert_eq!(copy.kind, MsgObjKind::Chat);
    let query = notify_query(&[("entityId", &anchor.from), ("sessionId", &anchor.session_id), ("messageId", &anchor.msg_id)]);
    assert!(copy.content.content.contains(&format!("https://test.buckyos.io/messagehub?{query}")));
    let v = send(c, goal("d6", NotifyLevel::Quiet), agent_ctx()).await.unwrap();
    assert!(copies(&v).is_empty());
    let v = send(c, goal("d7", NotifyLevel::Urgent), agent_ctx()).await.unwrap();
    assert_eq!(v.deliveries.len(), 3, "the default is one of them");
    let v = send(c, NotifySendReq::notice("alice", "Backup", "", "d8"), app_ctx("notes", "alice"))
        .await
        .unwrap();
    assert!(copies(&v).is_empty(), "no Agent's notification");

    // Notifications in it do not push the conversation out of the list.
    for n in 0..40 {
        send(c, goal(&format!("flood-{n}"), NotifyLevel::Normal), agent_ctx()).await.unwrap();
    }
    assert_eq!(list(user_ctx("alice")).await.unwrap().conversations.len(), 3);

    // A new chat made the default: it gets them before a word was said in it.
    let created = c
        .handle_create_session(
            MsgCenterCreateSessionReq {
                owner: alice(),
                peer_did: jarvis(),
                session_id: None,
                title: Some("Fresh".into()),
                binding: None,
                origin: None,
                set_default: true,
                memory_mode: SessionMemoryMode::NoWrite,
            },
            user_ctx("alice"),
        )
        .await
        .unwrap();
    let default = list(user_ctx("alice")).await.unwrap().default.unwrap();
    assert_eq!((&default.session_id, default.platform.as_str()), (&created.session_id, "native"));
    // The Agent reads how the owner created it; another one's Agent does not.
    let state = c
        .handle_get_session_state(alice(), created.session_id.clone(), agent_ctx())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(state.memory_mode, SessionMemoryMode::NoWrite);
    assert!(c
        .handle_get_session_state(bob(), created.session_id.clone(), agent_ctx())
        .await
        .is_err());
    let v = send(c, goal("d9", NotifyLevel::Normal), agent_ctx()).await.unwrap();
    assert_eq!(copies(&v), [created.session_id.clone()]);
    assert_eq!((v.deliveries[0].to.as_str(), v.deliveries[0].platform.as_str()), (alice().to_string().as_str(), "native"));
    assert_eq!(v.deliveries[0].to_session.as_deref(), Some(created.session_id.as_str()));
    let seen = session_records(c, &jarvis(), &created.session_id).await;
    assert_eq!(seen.iter().filter(|r| r.msg_kind == MsgObjKind::Event).count(), 1);

    // Archiving keeps it. Deleted, the next one is created by whoever asks
    // for it first: here a notification.
    c.handle_archive_session(alice(), created.session_id.clone(), user_ctx("alice")).await.unwrap();
    assert!(list(user_ctx("alice")).await.unwrap().default.is_some());
    c.handle_delete_session(alice(), created.session_id.clone(), user_ctx("alice")).await.unwrap();
    assert_eq!(list(user_ctx("alice")).await.unwrap().default, None);
    let v = send(c, goal("d9-deleted", NotifyLevel::Normal), agent_ctx()).await.unwrap();
    let replaced = list(user_ctx("alice")).await.unwrap().default.unwrap();
    assert_ne!(replaced.session_id, created.session_id);
    assert_eq!(copies(&v), [replaced.session_id.clone()]);
    let own = c
        .handle_get_session_state(alice(), replaced.session_id.clone(), user_ctx("alice"))
        .await
        .unwrap()
        .unwrap();
    assert!(own.registered && own.peer_did == Some(jarvis()) && own.origin.as_deref() == Some("manual"));

    // A default whose tunnel is gone does not swallow anything: the main
    // native chat stands in.
    set(tg.to_string(), Some("tg:jarvis-bot:777"), user_ctx("alice")).await.unwrap();
    c.clear_tunnel_registry();
    let v = send(c, goal("d10", NotifyLevel::Normal), agent_ctx()).await.unwrap();
    assert_eq!(copies(&v), [picked]);
    assert_eq!(list(user_ctx("alice")).await.unwrap().default.unwrap().session_id, "tg:jarvis-bot:777");
}

#[tokio::test]
async fn there_always_is_a_default_session() {
    let env = env().await;
    let c = &env.center;
    let get_as = |native: bool, ctx: RPCContext| {
        c.handle_get_default_session(
            MsgCenterGetDefaultSessionReq { owner: alice(), peer_did: jarvis(), native },
            ctx,
        )
    };
    let get = || async { get_as(false, user_ctx("alice")).await.unwrap() };
    let create = |title: &str| {
        c.handle_create_session(
            MsgCenterCreateSessionReq {
                owner: alice(),
                peer_did: jarvis(),
                session_id: None,
                title: Some(title.into()),
                binding: None,
                origin: None,
                set_default: false,
                memory_mode: SessionMemoryMode::Normal,
            },
            user_ctx("alice"),
        )
    };
    let delete = |sid: &str| c.handle_delete_session(alice(), sid.to_string(), user_ctx("alice"));
    let goal = |key: &str| {
        let mut req = work_question(key, NotifyLevel::Normal);
        req.source = Some(NotifySource { goal_id: Some("goal-1".into()), ..Default::default() });
        req
    };
    assert!(get_as(false, user_ctx("bob")).await.is_err());
    assert!(get_as(false, agent_ctx()).await.is_err(), "an Agent creates no session of its owner");

    // The earliest chat the user started, not an App's.
    let app = create("in an App").await.unwrap();
    c.handle_update_owner_ui_session_state(
        alice(),
        app.session_id.clone(),
        "ui.source".into(),
        json!("aiworkspace"),
        user_ctx("alice"),
    )
    .await
    .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(3)).await;
    let first = create("first").await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(3)).await;
    let second = create("second").await.unwrap();
    let default = get().await;
    assert_eq!(default.session_id, first.session_id);
    assert_eq!(get().await, default, "asking again changes nothing");
    let v = send(c, goal("g1"), agent_ctx()).await.unwrap();
    assert_eq!(v.deliveries[0].session_id, first.session_id);

    // Deleted: a new chat, not one of the others; as often as it happens.
    let mut seen = vec![first.session_id.clone(), second.session_id.clone(), app.session_id.clone()];
    let mut current = default;
    for _ in 0..2 {
        delete(&current.session_id).await.unwrap();
        current = get().await;
        assert!(!seen.contains(&current.session_id), "{}", current.session_id);
        seen.push(current.session_id.clone());
    }
    // Deleting another chat does not touch it.
    delete(&second.session_id).await.unwrap();
    assert_eq!(get().await, current);

    // Also where the process ended before the deletion reached the default.
    let key = format!("default:{}", jarvis().to_string());
    let row = c
        .msg_box_db
        .get_owner_ui_session_state(&alice(), &key, "default_session")
        .await
        .unwrap()
        .unwrap();
    delete(&current.session_id).await.unwrap();
    c.msg_box_db
        .upsert_owner_ui_session_state(&alice(), &key, "default_session", &row.value, next_ms())
        .await
        .unwrap();
    let before = current.session_id.clone();
    current = get().await;
    assert_ne!(current.session_id, before);

    // Calls at the same time agree.
    delete(&current.session_id).await.unwrap();
    let (a, b) = tokio::join!(get(), get());
    assert_eq!(a, b);

    // A tunnel conversation as the default: a writable chat is another call,
    // which leaves the default alone.
    let tg = DID::new("msgtunnel", "777.user.tg-main");
    c.register_tunnel("tg-main".into(), DID::new("bns", "tg-box"), "telegram".into())
        .unwrap();
    user_says(c, &tg, "tg:jarvis-bot:777", next_ms()).await;
    c.handle_set_default_session(
        MsgCenterSetDefaultSessionReq {
            owner: alice(),
            peer_did: jarvis(),
            to: tg.to_string(),
            to_session: Some("tg:jarvis-bot:777".into()),
        },
        user_ctx("alice"),
    )
    .await
    .unwrap();
    let default = get().await;
    assert_eq!(default.session_id, "tg:jarvis-bot:777");
    let writable = get_as(true, user_ctx("alice")).await.unwrap();
    assert_eq!((&writable.session_id, writable.platform.as_str()), (&a.session_id, "native"));
    assert_eq!(get().await, default);

    // Without any chat with the peer one is created.
    let other = c
        .handle_get_default_session(
            MsgCenterGetDefaultSessionReq { owner: alice(), peer_did: bob(), native: false },
            user_ctx("alice"),
        )
        .await
        .unwrap();
    assert_eq!(other.platform, "native");
}

fn code_of<T: std::fmt::Debug>(result: Result<T, RPCErrors>) -> String {
    match result {
        Err(RPCErrors::Detailed(detail)) => detail.code,
        other => panic!("expected a detailed error, got {other:?}"),
    }
}

#[tokio::test]
async fn an_app_notifies_when_it_declares_it_and_the_user_has_not_turned_it_off() {
    let env = env().await;
    let c = &env.center;
    let notice = |key: &str| NotifySendReq::notice("alice", "Hello", "", key);
    let set = |ctx: RPCContext, app: &str, enabled: bool| {
        let params = json!({ "app_instance_id": app, "enabled": enabled });
        async move { call::<NotifyApp>(c, METHOD_NOTIFY_SET_APP, params, ctx).await }
    };

    send(c, notice("1"), app_ctx("notes", "alice")).await.unwrap();
    send(c, notice("2"), user_in_app("notes", "alice", "alice")).await.unwrap();
    for ctx in [app_ctx("silent", "alice"), user_in_app("silent", "alice", "alice")] {
        assert_eq!(code_of(send(c, notice("3"), ctx).await), NOTIFY_ERR_NOT_DECLARED);
    }
    assert_eq!(
        code_of(send(c, notice("3"), app_ctx("gone.example.com", "alice")).await),
        NOTIFY_ERR_NOT_DECLARED
    );
    assert_eq!(
        code_of(send(c, notice("3"), app_ctx("unapproved", "alice")).await),
        NOTIFY_ERR_DISABLED
    );
    // System services, the pages of the system, an Agent and its own page are not checked.
    for (key, ctx) in [
        ("s1", system_ctx()),
        ("s2", user_ctx("alice")),
        ("s3", agent_ctx()),
        ("s4", user_in_app("jarvis.test.buckyos.io", "alice", "alice")),
    ] {
        send(c, notice(key), ctx).await.unwrap();
    }

    let off = set(user_ctx("alice"), "notes@alice", false).await.unwrap();
    assert!(off.declared && !off.enabled && off.last_sent_at_ms.is_some());
    assert_eq!(
        code_of(send(c, notice("4"), app_ctx("notes", "alice")).await),
        NOTIFY_ERR_DISABLED
    );
    // Another user's choice is their own; what was sent stays readable and withdrawable.
    let to_bob = send(
        c,
        NotifySendReq::notice("bob", "Hello", "", "b"),
        user_in_app("notes", "alice", "bob"),
    )
    .await
    .unwrap();
    let listed: NotifyListResult =
        call(c, METHOD_NOTIFY_LIST, json!({ "app_id": "notes" }), app_ctx("notes", "alice"))
            .await
            .unwrap();
    assert_eq!(listed.items.len(), 2);
    let withdrawn: NotifyView = call(
        c,
        METHOD_NOTIFY_CANCEL,
        json!({ "notify_id": listed.items[0].notify_id }),
        user_in_app("notes", "alice", "alice"),
    )
    .await
    .unwrap();
    assert_eq!(withdrawn.status, NotifyStatus::Canceled);
    assert_eq!(to_bob.to_user, "bob");

    assert!(set(user_ctx("alice"), "notes@alice", true).await.unwrap().enabled);
    send(c, notice("4"), app_ctx("notes", "alice")).await.unwrap();
    assert!(set(user_ctx("alice"), "unapproved@alice", true).await.unwrap().enabled);
    send(c, notice("5"), app_ctx("unapproved", "alice")).await.unwrap();
    assert_eq!(
        code_of(set(user_ctx("alice"), "silent@alice", true).await),
        NOTIFY_ERR_NOT_DECLARED
    );
    // Only the user's own system pages (and system services by name) change the settings.
    for ctx in [
        app_ctx("notes", "alice"),
        user_in_app("notes", "alice", "alice"),
        agent_ctx(),
        system_ctx(),
    ] {
        assert!(set(ctx, "notes@alice", false).await.is_err());
    }
    let by_system: NotifyApp = call(
        c,
        METHOD_NOTIFY_SET_APP,
        json!({ "app_instance_id": "notes@alice", "enabled": false, "to_user": "alice" }),
        system_ctx(),
    )
    .await
    .unwrap();
    assert!(!by_system.enabled);

    let apps: NotifyListAppsResult =
        call(c, METHOD_NOTIFY_LIST_APPS, json!({}), user_ctx("alice")).await.unwrap();
    let rows: Vec<_> = apps
        .apps
        .iter()
        .map(|a| (a.app_id.as_str(), a.installed, a.declared, a.enabled))
        .collect();
    assert_eq!(rows, [("notes", true, true, false), ("unapproved", true, true, true)]);
    let of_bob: NotifyListAppsResult =
        call(c, METHOD_NOTIFY_LIST_APPS, json!({}), user_ctx("bob")).await.unwrap();
    assert_eq!(of_bob.apps.len(), 1, "an App of another user that notified bob");
    assert!(of_bob.apps[0].enabled && of_bob.apps[0].last_sent_at_ms.is_some());
    assert!(call::<NotifyListAppsResult>(
        c,
        METHOD_NOTIFY_LIST_APPS,
        json!({ "to_user": "alice" }),
        user_ctx("bob")
    )
    .await
    .is_err());
}

#[tokio::test]
async fn the_summary_counts_open_notifications_and_unread_messages() {
    let env = env().await;
    let c = &env.center;
    let summary = |ctx: RPCContext, params: Value| async move {
        call::<NotifySummary>(c, METHOD_NOTIFY_SUMMARY, params, ctx).await
    };
    let open_of = |ctx: RPCContext| async move {
        call::<NotifyListResult>(c, METHOD_NOTIFY_LIST, json!({ "status": ["open"] }), ctx)
            .await
            .unwrap()
            .items
            .len() as u64
    };
    assert_eq!(summary(user_ctx("alice"), json!({})).await.unwrap(), NotifySummary::default());

    let mut todo = NotifySendReq::notice("alice", "Review", "", "t1");
    todo.category = Some(NotifyCategory::Todo);
    let todo = send(c, todo, system_ctx()).await.unwrap();
    let mut quiet = NotifySendReq::notice("alice", "Quiet", "", "q1");
    quiet.level = Some(NotifyLevel::Quiet);
    send(c, quiet, app_ctx("notes", "alice")).await.unwrap();
    let ask = send(c, work_question("ask", NotifyLevel::Normal), app_ctx("notes", "alice"))
        .await
        .unwrap();
    let read = send(c, NotifySendReq::notice("alice", "News", "", "n1"), app_ctx("notes", "alice"))
        .await
        .unwrap();
    send(c, NotifySendReq::notice("alice", "From jarvis", "", "a1"), agent_ctx()).await.unwrap();
    send(c, NotifySendReq::notice("bob", "Hi bob", "", "b1"), system_ctx()).await.unwrap();

    let counts = summary(user_ctx("alice"), json!({})).await.unwrap().notify;
    assert_eq!((counts.open, counts.todo, counts.agent, counts.app), (4, 1, 1, 2), "a quiet notice is not counted");
    assert_eq!(counts.open, open_of(user_ctx("alice")).await);

    let home = read.home.clone().unwrap();
    let rec = record(c, &alice(), &home.record_id).await;
    c.update_record_state_internal(rec, RecipientState::Read).await.unwrap();
    env.tasks.answer(ask.task_id.as_ref().unwrap(), NotifyAnswer::option("pg"));
    call::<NotifyView>(
        c,
        METHOD_NOTIFY_DISMISS,
        json!({ "notify_id": todo.notify_id }),
        user_ctx("alice"),
    )
    .await
    .unwrap();
    let counts = summary(user_ctx("alice"), json!({})).await.unwrap().notify;
    assert_eq!((counts.open, counts.todo, counts.agent, counts.app), (1, 0, 1, 0));
    assert_eq!(counts.open, open_of(user_ctx("alice")).await);

    // Messages: not the notifications, not what is muted.
    assert_eq!(summary(user_ctx("alice"), json!({})).await.unwrap().messages.unread, 0);
    c.handle_grant_temporary_access(vec![bob(), zone()], "chat".into(), 3600, Some(alice()), in_process())
        .await
        .unwrap();
    for (from, session) in [
        (bob(), "work"),
        (bob(), "work"),
        (bob(), "noise"),
        (zone(), "from-the-notify-sender"),
    ] {
        c.handle_dispatch(
            MsgObject {
                from,
                to: vec![alice()],
                to_session: Some(session.into()),
                kind: MsgObjKind::Chat,
                created_at_ms: next_ms(),
                content: MsgContent {
                    format: Some(MsgContentFormat::TextPlain),
                    content: "hi".into(),
                    ..Default::default()
                },
                ..Default::default()
            },
            None,
            None,
            in_process(),
        )
        .await
        .unwrap();
    }
    let unread = |ctx: RPCContext| async move {
        call::<NotifySummary>(c, METHOD_NOTIFY_SUMMARY, json!({}), ctx).await.unwrap().messages.unread
    };
    let total = unread(user_ctx("alice")).await;
    assert!(total >= 3, "{total}");
    let mute = |muted: bool| async move {
        c.update_owner_ui_session_state_internal(alice(), "noise".into(), "ui.muted".into(), json!(muted))
            .await
            .unwrap();
    };
    mute(true).await;
    assert_eq!(unread(user_ctx("alice")).await, total - 1);
    mute(false).await;
    assert_eq!(unread(user_ctx("alice")).await, total);

    assert_eq!(
        summary(system_ctx(), json!({ "to_user": "alice" })).await.unwrap().notify.open,
        1
    );
    for (ctx, params) in [
        (system_ctx(), json!({})),
        (user_ctx("bob"), json!({ "to_user": "alice" })),
        (app_ctx("notes", "alice"), json!({})),
        (user_in_app("notes", "alice", "alice"), json!({})),
        (agent_ctx(), json!({})),
    ] {
        assert!(summary(ctx, params).await.is_err());
    }
}

#[tokio::test]
async fn an_input_has_a_task_and_its_status_comes_from_it() {
    let env = env().await;
    let c = &env.center;
    let view = send(c, work_question("ask-1", NotifyLevel::Timely), app_ctx("notes", "alice"))
        .await
        .unwrap();
    let task_id = view.task_id.clone().unwrap();
    assert_eq!(view.status, NotifyStatus::Open);
    let task = env.tasks.get(&task_id).await.unwrap();
    assert_eq!(task.schema_id, HUMAN_INPUT_TASK_SCHEMA_ID);
    assert_eq!(task.assignees, Some(vec!["alice".to_string()]));
    assert_eq!(task.idempotency_key, format!("notify:{}", view.notify_id));
    let input: NotifyTaskInput = serde_json::from_value(task.input.clone()).unwrap();
    assert_eq!(input.notify.notify_id, view.notify_id);
    let grants = env.tasks.grants.lock().unwrap().clone();
    assert!(grants.iter().any(|(_, g)| g.subject
        == TaskGrantSubject::User { user_id: "alice".into() }
        && g.actions == vec![TaskAction::ReadResult]));
    assert!(grants.iter().any(|(_, g)| g.subject
        == TaskGrantSubject::Principal {
            user_id: "alice".into(),
            app_id: "app:notes@alice".into()
        }
        && g.actions.contains(&TaskAction::Control)));
    let msg = c
        .get_message_internal(ObjIdOf(&view.home.as_ref().unwrap().msg_id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(notify_message_data(&msg).unwrap().task_id, Some(task_id.clone()));

    env.tasks.answer(&task_id, NotifyAnswer::option("pg"));
    let done = get(c, &view.notify_id, app_ctx("notes", "alice")).await.unwrap();
    assert_eq!(done.status, NotifyStatus::Answered);
    assert_eq!(done.result.as_ref().unwrap().option(), Some("pg"));

    let second = send(c, work_question("ask-2", NotifyLevel::Normal), app_ctx("notes", "alice"))
        .await
        .unwrap();
    env.tasks
        .answer(second.task_id.as_ref().unwrap(), NotifyAnswer::dismiss());
    assert_eq!(
        get(c, &second.notify_id, user_ctx("alice")).await.unwrap().status,
        NotifyStatus::Dismissed
    );
    // Nothing to ack on an input.
    assert!(call::<NotifyView>(c, METHOD_NOTIFY_ACK, json!({"notify_id": second.notify_id}), user_ctx("alice"))
        .await
        .is_err());
    // Replay: same task, no second create.
    send(c, work_question("ask-1", NotifyLevel::Timely), app_ctx("notes", "alice"))
        .await
        .unwrap();
    assert_eq!(env.tasks.count(), 2);
}

#[allow(non_snake_case)]
fn ObjIdOf(s: &str) -> ndn_lib::ObjId {
    ndn_lib::ObjId::new(s).unwrap()
}

#[tokio::test]
async fn ack_dismiss_cancel_and_expiry() {
    let env = env().await;
    let c = &env.center;
    user_says(c, &alice(), "chat-a", next_ms()).await;
    let n = send(c, NotifySendReq::notice("alice", "Reminder", "Water the plants", "r1"), agent_ctx())
        .await
        .unwrap();
    assert_eq!(n.status, NotifyStatus::Open);
    // The Agent acknowledges on the user's behalf.
    let acked: NotifyView = call(
        c,
        METHOD_NOTIFY_ACK,
        json!({"notify_id": n.notify_id, "on_behalf": "jarvis in ui-1"}),
        agent_ctx(),
    )
    .await
    .unwrap();
    assert_eq!(acked.status, NotifyStatus::Read);
    assert_eq!(acked.acked_by.as_deref(), Some("jarvis in ui-1"));

    let m = send(c, NotifySendReq::notice("alice", "News", "", "r2"), app_ctx("notes", "alice"))
        .await
        .unwrap();
    // Reading the home record is reading the notice.
    let home = m.home.clone().unwrap();
    let rec = record(c, &alice(), &home.record_id).await;
    c.update_record_state_internal(rec, RecipientState::Read).await.unwrap();
    assert_eq!(get(c, &m.notify_id, user_ctx("alice")).await.unwrap().status, NotifyStatus::Read);
    let dismissed: NotifyView =
        call(c, METHOD_NOTIFY_DISMISS, json!({"notify_id": m.notify_id}), user_ctx("alice")).await.unwrap();
    assert_eq!(dismissed.status, NotifyStatus::Dismissed);
    assert_eq!(record(c, &alice(), &home.record_id).await.state, RecipientState::Archived);

    let k = send(c, NotifySendReq::notice("alice", "Old", "", "r3"), app_ctx("notes", "alice"))
        .await
        .unwrap();
    let canceled: NotifyView = call(
        c,
        METHOD_NOTIFY_CANCEL,
        json!({"notify_id": k.notify_id, "reason": "no_longer_needed"}),
        app_ctx("notes", "alice"),
    )
    .await
    .unwrap();
    assert_eq!(canceled.status, NotifyStatus::Canceled);
    assert_eq!(canceled.closed_reason.as_deref(), Some("no_longer_needed"));

    let ask = send(c, work_question("ask", NotifyLevel::Normal), agent_ctx()).await.unwrap();
    let stopped: NotifyView = call(
        c,
        METHOD_NOTIFY_CANCEL,
        json!({"notify_id": ask.notify_id, "reason": "turn_stopped"}),
        agent_ctx(),
    )
    .await
    .unwrap();
    assert_eq!(stopped.status, NotifyStatus::Canceled);
    assert_eq!(stopped.closed_reason.as_deref(), Some("turn_stopped"));

    let mut soon = NotifySendReq::notice("alice", "Soon", "", "e1");
    soon.expires_at_ms = Some(1);
    let soon = send(c, soon, app_ctx("notes", "alice")).await.unwrap();
    let mut late = work_question("e2", NotifyLevel::Quiet);
    late.expires_at_ms = Some(1);
    let late = send(c, late, app_ctx("notes", "alice")).await.unwrap();
    let answered = send(c, work_question("e3", NotifyLevel::Quiet), app_ctx("notes", "alice"))
        .await
        .unwrap();
    env.tasks.answer(answered.task_id.as_ref().unwrap(), NotifyAnswer::text("ok"));
    c.sweep_notifies().await.unwrap();
    assert_eq!(get(c, &soon.notify_id, user_ctx("alice")).await.unwrap().status, NotifyStatus::Expired);
    let late = get(c, &late.notify_id, user_ctx("alice")).await.unwrap();
    assert_eq!(late.status, NotifyStatus::Expired);
    assert_eq!(late.closed_reason.as_deref(), Some("expired"));
    let open: NotifyListResult = call(
        c,
        METHOD_NOTIFY_LIST,
        json!({"status": ["open", "read"]}),
        user_ctx("alice"),
    )
    .await
    .unwrap();
    assert!(open.items.iter().all(|v| !v.status.is_closed()));
    let rows = c.notifies.get(&answered.notify_id).await.unwrap().unwrap();
    assert_eq!(rows.state, crate::notify::NotifyRowState::Closed, "the sweep closes answered rows");
}

async fn unread_of(center: &MessageCenter, session: &str) -> u64 {
    center
        .list_sessions_scoped(alice(), None, None, None, None, None, Some(SessionListOrder::Activity))
        .await
        .unwrap()
        .items
        .iter()
        .find(|s| s.session_id == session)
        .map(|s| s.unread_count as u64)
        .unwrap_or(0)
}

#[tokio::test]
async fn a_quiet_notice_counts_as_read() {
    let env = env().await;
    let c = &env.center;
    let mut quiet = NotifySendReq::notice("alice", "Bob follows you", "", "q1");
    quiet.level = Some(NotifyLevel::Quiet);
    let view = send(c, quiet, app_ctx("notes", "alice")).await.unwrap();
    assert_eq!(view.status, NotifyStatus::Read);
    assert_eq!(get(c, &view.notify_id, user_ctx("alice")).await.unwrap().status, NotifyStatus::Read);
    let summary: NotifySummary = call(c, METHOD_NOTIFY_SUMMARY, json!({}), user_ctx("alice")).await.unwrap();
    assert_eq!(summary.notify, NotifyOpenCounts::default(), "not behind the bell");
    let list = |status: &'static str| async move {
        call::<NotifyListResult>(c, METHOD_NOTIFY_LIST, json!({ "status": [status] }), user_ctx("alice"))
            .await
            .unwrap()
            .items
    };
    assert!(list("open").await.is_empty());
    assert_eq!(list("read").await.len(), 1);
    let records = session_records(c, &alice(), "sysnotify:app").await;
    assert_eq!(records.len(), 1, "kept in its session");
    assert_eq!(records[0].state, RecipientState::Read);
    assert_eq!(unread_of(c, "sysnotify:app").await, 0);

    // A quiet question still waits for its answer.
    let ask = send(c, work_question("ask", NotifyLevel::Quiet), app_ctx("notes", "alice"))
        .await
        .unwrap();
    assert_eq!(ask.status, NotifyStatus::Open);
    let summary: NotifySummary = call(c, METHOD_NOTIFY_SUMMARY, json!({}), user_ctx("alice")).await.unwrap();
    assert_eq!(summary.notify.open, 1);

    let dismissed: NotifyView =
        call(c, METHOD_NOTIFY_DISMISS, json!({"notify_id": view.notify_id}), user_ctx("alice")).await.unwrap();
    assert_eq!(dismissed.status, NotifyStatus::Dismissed);
}

#[tokio::test]
async fn an_ended_input_leaves_nothing_unread() {
    let env = env().await;
    let c = &env.center;
    let state_of = |record_id: String| async move { record(c, &alice(), &record_id).await.state };
    let home = |view: &NotifyView| state_of(view.home.clone().unwrap().record_id);
    let ask = |key: &'static str| work_question(key, NotifyLevel::Normal);

    let answered = send(c, ask("answered"), app_ctx("notes", "alice")).await.unwrap();
    let canceled = send(c, ask("canceled"), app_ctx("notes", "alice")).await.unwrap();
    let mut expired = ask("expired");
    expired.expires_at_ms = Some(1);
    let expired = send(c, expired, app_ctx("notes", "alice")).await.unwrap();
    let waiting = send(c, ask("waiting"), app_ctx("notes", "alice")).await.unwrap();
    for view in [&answered, &canceled, &expired, &waiting] {
        assert_eq!(home(view).await, RecipientState::Unread);
    }
    assert_eq!(unread_of(c, "sysnotify:app").await, 4);

    call::<NotifyView>(
        c,
        METHOD_NOTIFY_CANCEL,
        json!({"notify_id": canceled.notify_id, "reason": "no_longer_needed"}),
        app_ctx("notes", "alice"),
    )
    .await
    .unwrap();
    // The answer goes to TaskMgr: msg-center learns of it in its sweep.
    env.tasks.answer(answered.task_id.as_ref().unwrap(), NotifyAnswer::option("pg"));
    c.sweep_notifies().await.unwrap();
    assert_eq!(
        [home(&canceled).await, home(&answered).await, home(&expired).await, home(&waiting).await],
        [RecipientState::Read, RecipientState::Read, RecipientState::Read, RecipientState::Unread],
        "withdrawn by its sender, answered, expired, still waiting"
    );
    assert_eq!(unread_of(c, "sysnotify:app").await, 1);
    assert_eq!(get(c, &answered.notify_id, user_ctx("alice")).await.unwrap().status, NotifyStatus::Answered);

    // Answered before its sender withdrew it: the answer stays, and so does read.
    env.tasks.answer(waiting.task_id.as_ref().unwrap(), NotifyAnswer::text("ok"));
    let late: NotifyView = call(
        c,
        METHOD_NOTIFY_CANCEL,
        json!({"notify_id": waiting.notify_id}),
        app_ctx("notes", "alice"),
    )
    .await
    .unwrap();
    assert_eq!(late.status, NotifyStatus::Answered);
    assert_eq!(home(&waiting).await, RecipientState::Read);
    assert_eq!(unread_of(c, "sysnotify:app").await, 0);

    // An Agent's urgent question is unread at home and in the conversation.
    user_says(c, &alice(), "chat-a", next_ms()).await;
    let urgent = send(c, work_question("urgent", NotifyLevel::Urgent), agent_ctx()).await.unwrap();
    let copy = urgent.deliveries.iter().find(|d| d.platform == "native").unwrap();
    let copy_id = MessageCenter::build_record_id(
        &alice(),
        &MailboxKind::Inbox,
        &ObjIdOf(copy.msg_id.as_ref().unwrap()),
        "inbox",
    );
    c.handle_grant_temporary_access(vec![jarvis()], "chat".into(), 3600, Some(alice()), in_process())
        .await
        .unwrap();
    let delivered = c
        .get_message_internal(ObjIdOf(copy.msg_id.as_ref().unwrap()))
        .await
        .unwrap()
        .unwrap();
    c.handle_dispatch(delivered, None, None, in_process()).await.unwrap();
    assert_eq!(home(&urgent).await, RecipientState::Unread);
    assert_eq!(state_of(copy_id.clone()).await, RecipientState::Unread);
    env.tasks.answer(urgent.task_id.as_ref().unwrap(), NotifyAnswer::option("sqlite"));
    c.sweep_notifies().await.unwrap();
    assert_eq!(home(&urgent).await, RecipientState::Read);
    assert_eq!(state_of(copy_id).await, RecipientState::Read, "its copy too");

    // A question asked as a chat message is the conversation's own message.
    let mut chat = work_question("ask:run:call", NotifyLevel::Timely);
    chat.source.as_mut().unwrap().event_type = Some("agent.question".into());
    let chat = send(c, chat, agent_ctx()).await.unwrap();
    let question = chat.question.clone().unwrap();
    env.tasks.answer(chat.task_id.as_ref().unwrap(), NotifyAnswer::option("pg"));
    c.sweep_notifies().await.unwrap();
    assert_eq!(state_of(question.record_id).await, RecipientState::Unread);
}

#[tokio::test]
async fn an_interrupted_send_resumes_with_the_same_key() {
    let env = env().await;
    let c = &env.center;
    user_says(c, &alice(), "chat-a", next_ms()).await;
    let req = work_question("crash", NotifyLevel::Normal);
    let first = send(c, req.clone(), agent_ctx()).await.unwrap();
    // Pretend the process died before the copy: drop the progress.
    let mut row = c.notifies.get(&first.notify_id).await.unwrap().unwrap();
    row.state = crate::notify::NotifyRowState::Delivering;
    row.deliveries.clear();
    row.observed.clear();
    row.home = None;
    row.task_granted = false;
    c.notifies.update(&row).await.unwrap();
    let second = send(c, req, agent_ctx()).await.unwrap();
    assert_eq!(second.notify_id, first.notify_id);
    assert_eq!(second.task_id, first.task_id);
    assert_eq!(second.home.as_ref().unwrap().record_id, first.home.as_ref().unwrap().record_id);
    assert_eq!(second.deliveries[0].msg_id, first.deliveries[0].msg_id);
    assert_eq!(env.tasks.count(), 1);
    assert_eq!(session_records(c, &alice(), "sysnotify:agent").await.len(), 1);
    let obs = session_records(c, &jarvis(), "chat-a").await;
    assert_eq!(obs.iter().filter(|r| r.msg_kind == MsgObjKind::Event).count(), 1);
}

#[derive(Default)]
struct IdentityCalls {
    verify: std::sync::atomic::AtomicUsize,
    resolve_user_did: std::sync::atomic::AtomicUsize,
    zone_agent: std::sync::atomic::AtomicUsize,
}

impl IdentityCalls {
    fn take(&self) -> (usize, usize, usize) {
        (
            self.verify.swap(0, Ordering::SeqCst),
            self.resolve_user_did.swap(0, Ordering::SeqCst),
            self.zone_agent.swap(0, Ordering::SeqCst),
        )
    }
}

struct CountingVerifier {
    inner: Verifier,
    calls: Arc<IdentityCalls>,
}

#[async_trait]
impl SessionTokenVerifier for CountingVerifier {
    async fn authorize(
        &self,
        _token: &str,
        _resource: &str,
        _action: &str,
    ) -> Result<(), RPCErrors> {
        Ok(())
    }

    async fn verify(&self, token: &str) -> Result<RPCSessionToken, RPCErrors> {
        self.calls.verify.fetch_add(1, Ordering::SeqCst);
        self.inner.verify(token).await
    }

    async fn resolve_user_did(&self, user_id: &str) -> Result<DID, RPCErrors> {
        self.calls.resolve_user_did.fetch_add(1, Ordering::SeqCst);
        self.inner.resolve_user_did(user_id).await
    }

    async fn zone_agent(&self, did: &DID) -> Result<Option<ZoneAgentInfo>, RPCErrors> {
        self.calls.zone_agent.fetch_add(1, Ordering::SeqCst);
        self.inner.zone_agent(did).await
    }
}

#[tokio::test]
async fn one_request_establishes_its_caller_once() {
    let e = env().await;
    let c = &e.center;
    let calls = Arc::new(IdentityCalls::default());
    c.set_token_verifier(Arc::new(CountingVerifier {
        inner: Verifier {
            key: DecodingKey::from_ed_components(TEST_PUBLIC_X).unwrap(),
        },
        calls: calls.clone(),
    }));
    let agent_app = || app_ctx("jarvis.test.buckyos.io", "alice");
    let send_req = || NotifySendReq::notice("alice", "Hi", "", "memo-1");

    let unscoped = send(c, send_req(), agent_app()).await.unwrap();
    let (verify, resolve, zone_agent) = calls.take();
    assert!(
        verify >= 2 && resolve >= 2 && zone_agent >= 1,
        "{verify} {resolve} {zone_agent}"
    );

    let scoped = serve_with_request_identity(send(c, send_req(), agent_app()))
        .await
        .unwrap();
    assert_eq!(scoped.notify_id, unscoped.notify_id);
    assert_eq!(calls.take(), (1, 1, 1));

    serve_with_request_identity(send(c, send_req(), agent_app()))
        .await
        .unwrap();
    assert_eq!(calls.take(), (1, 1, 1));

    let expired = token_expiring_at(
        "alice",
        TokenPrincipalKind::App,
        AuthTarget::app("jarvis.test.buckyos.io@alice".parse().unwrap()),
        buckyos_kit::buckyos_get_unix_timestamp() - 3600,
    );
    serve_with_request_identity(async {
        send(c, send_req(), agent_app()).await.unwrap();
        assert!(send(c, send_req(), expired).await.is_err());
    })
    .await;
    assert_eq!(calls.take().0, 2);

    let mut forged = agent_app();
    forged.token = Some(format!("{}x", forged.token.unwrap()));
    serve_with_request_identity(async {
        assert!(send(c, send_req(), forged.clone()).await.is_err());
        assert!(send(c, send_req(), forged.clone()).await.is_err());
    })
    .await;
    assert_eq!(calls.take().0, 2);
}

#[tokio::test]
async fn mailbox_owner_binding_follows_the_tokens_principal() {
    let env = env().await;
    let c = &env.center;
    let agent_token = || token(&jarvis().to_string(), TokenPrincipalKind::Agent, AuthTarget::app("jarvis.test.buckyos.io@alice".parse().unwrap()));
    for ctx in [agent_ctx, agent_token] {
        assert!(c.authorize_owner_read(&ctx(), &jarvis()).await.is_ok(), "own mailbox");
        assert!(c.authorize_owner_read(&ctx(), &alice()).await.is_ok(), "observes its owner");
        assert!(c.authorize_owner_read(&ctx(), &bob()).await.is_err(), "another owner");
        assert!(c.authorize_owner_write(&ctx(), &jarvis()).await.is_ok());
        assert!(c.authorize_owner_write(&ctx(), &alice()).await.is_err(), "observation is read-only");
    }
    let notes = || app_ctx("notes.example.com", "alice");
    assert!(c.authorize_owner_read(&notes(), &alice()).await.is_ok());
    assert!(c.authorize_owner_read(&notes(), &jarvis()).await.is_ok(), "the user observes its agent");
    assert!(c.authorize_owner_read(&notes(), &bob()).await.is_err());
    assert!(c.authorize_owner_write(&notes(), &alice()).await.is_ok());
    assert!(c.authorize_owner_write(&notes(), &jarvis()).await.is_err());
    assert!(c.authorize_owner_read(&user_ctx("bob"), &alice()).await.is_err());
    assert!(c.authorize_owner_read(&system_ctx(), &bob()).await.is_ok());
    assert!(c.authorize_owner_write(&in_process(), &bob()).await.is_ok());
}

#[tokio::test]
async fn ui_state_without_owner_is_the_callers_own() {
    let env = env().await;
    let c = &env.center;
    let set = |ctx: RPCContext, value: Value| c.handle_update_ui_session_state("s-1".into(), "draft".into(), value, ctx);
    set(user_ctx("alice"), json!("alice draft")).await.unwrap();
    set(user_ctx("bob"), json!("bob draft")).await.unwrap();
    let own = c.handle_get_ui_session_state("s-1".into(), "draft".into(), user_ctx("alice")).await.unwrap().unwrap();
    assert_eq!(own.value, json!("alice draft"));
    let via_owner = c
        .handle_get_owner_ui_session_state(alice(), "s-1".into(), "draft".into(), user_ctx("alice"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(via_owner.value, json!("alice draft"), "the same entry as the owner-scoped form");
    assert!(c.handle_get_owner_ui_session_state(alice(), "s-1".into(), "draft".into(), user_ctx("bob")).await.is_err());
    let bob = c.handle_list_ui_session_state("s-1".into(), user_ctx("bob")).await.unwrap();
    assert_eq!(bob.iter().map(|e| e.value.clone()).collect::<Vec<_>>(), vec![json!("bob draft")]);
    c.handle_update_ui_session_state("s-1".into(), "cursor".into(), json!(7), in_process()).await.unwrap();
    assert!(c.handle_get_ui_session_state("s-1".into(), "cursor".into(), user_ctx("alice")).await.unwrap().is_none(), "the shared namespace is not the user's");
}

async fn owner_notification_gateway(env: &Env) -> (String, tokio::task::JoinHandle<()>) {
    use axum::body::{to_bytes, Body};
    use axum::extract::{ConnectInfo, Request};
    use buckyos_http_server::{HttpServer, StreamInfo};
    use std::net::SocketAddr;

    let sync = Arc::new(crate::ZoneSync::new(
        env.center.clone(),
        Arc::new(crate::msg_tunnel::DeliveryExecutorMgr::new()),
    ));
    let server = Arc::new(crate::MsgCenterHttpServer::new(env.center.clone(), sync));
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", socket.local_addr().unwrap());
    let app = axum::Router::new()
        .route(
            "/kapi/control-panel",
            axum::routing::post(|axum::Json(rpc): axum::Json<Value>| async move {
                assert_eq!(rpc["method"], "owner.context");
                assert_eq!(rpc["params"]["alias"], "owner");
                axum::Json(json!({"result": {
                    "owner_user_id": "alice", "owner_did": alice(), "caller_did": jarvis(),
                    "zone_did": zone(), "read_only": false
                }}))
            }),
        )
        .fallback(
            move |ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request| async move {
                let (parts, body) = req.into_parts();
                let bytes = to_bytes(body, 1 << 20).await.unwrap();
                server
                    .serve_request(
                        buffered_request(parts, bytes),
                        StreamInfo::new(peer.to_string()),
                    )
                    .await
                    .unwrap()
                    .map(Body::new)
            },
        );
    let task = tokio::spawn(async move {
        axum::serve(
            socket,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap()
    });
    (origin, task)
}

#[tokio::test]
async fn owner_notification_keys_and_answers_cross_the_message_center_http_boundary() {
    let env = env().await;
    let (origin, task) = owner_notification_gateway(&env).await;
    let endpoint = format!("{origin}/kapi/msg-center");
    let agent = MsgCenterClient::new(kRPC::kRPC::new(&endpoint, agent_ctx().token));
    let alice_client = MsgCenterClient::new(kRPC::kRPC::new(&endpoint, user_ctx("alice").token));
    let bob_client = MsgCenterClient::new(kRPC::kRPC::new(&endpoint, user_ctx("bob").token));

    let key = "xcall:owner:notify:review";
    let notice = NotifySendReq::notice("alice", "Ready", "The review is ready", key);
    let (first, second) =
        tokio::join!(agent.notify_send(notice.clone()), agent.notify_send(notice));
    let first = first.unwrap();
    let second = second.unwrap();
    assert_eq!(first.notify_id, second.notify_id);
    assert_eq!(
        first.home.as_ref().unwrap().record_id,
        second.home.as_ref().unwrap().record_id
    );
    assert_eq!(
        first.source.agent_did.as_deref(),
        Some(jarvis().to_string().as_str())
    );
    let home = &first.home.as_ref().unwrap().session_id;
    assert_eq!(session_records(&env.center, &alice(), home).await.len(), 1);
    let changed = NotifySendReq::notice("alice", "Ready", "The review moved", key);
    let error = agent.notify_send(changed).await.unwrap_err();
    assert!(matches!(error, RPCErrors::Detailed(detail) if detail.code == "IDEMPOTENCY_CONFLICT"));
    assert_eq!(session_records(&env.center, &alice(), home).await.len(), 1);
    assert_eq!(
        alice_client
            .notify_get(&first.notify_id)
            .await
            .unwrap()
            .status,
        NotifyStatus::Open
    );
    assert!(bob_client.notify_get(&first.notify_id).await.is_err());
    assert!(agent
        .notify_send(NotifySendReq::notice(
            "bob",
            "Ready",
            "The review is ready",
            key
        ))
        .await
        .is_err());

    let question = NotifySendReq::input(
        "alice",
        "Proceed?",
        "Proceed?",
        vec![],
        true,
        "xcall:owner:ask:review",
    );
    let pending = agent.notify_send(question.clone()).await.unwrap();
    let replay = agent.notify_send(question).await.unwrap();
    assert_eq!(pending.notify_id, replay.notify_id);
    assert_eq!(pending.task_id, replay.task_id);
    assert_eq!(env.tasks.count(), 1);
    assert_eq!(
        agent.notify_get(&pending.notify_id).await.unwrap().status,
        NotifyStatus::Open
    );
    env.tasks.answer(
        pending.task_id.as_ref().unwrap(),
        NotifyAnswer::text("Proceed"),
    );
    let answered = agent.notify_get(&pending.notify_id).await.unwrap();
    assert_eq!(answered.status, NotifyStatus::Answered);
    assert_eq!(answered.result.unwrap().text(), Some("Proceed"));
    assert_eq!(session_records(&env.center, &alice(), home).await.len(), 2);
    eprintln!(
        "MessageCenter fixture notify_id={} ask_ref={} task_id={}",
        first.notify_id,
        answered.notify_id,
        pending.task_id.unwrap()
    );
    task.abort();
}

#[tokio::test]
#[ignore = "requires faketime, built agent_tool and rootfs with packaged owner extensions and Deno"]
async fn owner_notify_without_a_key_delivers_one_card_per_two_hour_window() {
    let env = env().await;
    let (origin, task) = owner_notification_gateway(&env).await;
    let root = std::env::var_os("BUCKYOS_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rootfs"));
    let binary = std::env::current_exe().unwrap();
    let agent_tool = binary
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("agent_tool");
    let agent_token = agent_ctx().token.unwrap();

    let mut ids = Vec::new();
    for (time, expected_cards) in [("00:59:59", 1), ("01:59:59", 1), ("02:00:00", 2)] {
        let output = tokio::process::Command::new("faketime")
            .args(["--exclude-monotonic", "-f", &format!("2026-11-20 {time}")])
            .arg(&agent_tool)
            .args(["xcall", "owner", "notify", "text=Review ready"])
            .env("TZ", "UTC")
            .env("BUCKYOS_ROOT", &root)
            .env("BUCKYOS_TOOL_ENDPOINT", &origin)
            .env("BUCKYOS_APPCLIENT_SESSION_TOKEN", &agent_token)
            .output()
            .await
            .unwrap();
        assert!(
            output.status.success(),
            "{} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
        let notice: NotifyView =
            serde_json::from_value(receipt["detail"]["result"].clone()).unwrap();
        assert_eq!(notice.source.agent_did, Some(jarvis().to_string()));
        let home = notice.home.unwrap();
        let cards = session_records(&env.center, &alice(), &home.session_id).await;
        assert!(cards.iter().any(|card| card.record_id == home.record_id));
        assert_eq!(cards.len(), expected_cards, "{time} UTC");
        ids.push(notice.notify_id);
    }
    assert_eq!(ids[0], ids[1]);
    assert_ne!(ids[1], ids[2]);
    eprintln!("owner notify time-window receipts: {ids:?}");
    task.abort();
}

/// Identity from Zone config, read the way `RuntimeSessionTokenVerifier`
/// reads it, from a source that records every read.
struct ConfigVerifier {
    key: DecodingKey,
    source: Arc<crate::zone_agent::test_support::CountingSource>,
}

#[async_trait]
impl SessionTokenVerifier for ConfigVerifier {
    async fn authorize(&self, _token: &str, _resource: &str, _action: &str) -> Result<(), RPCErrors> {
        Ok(())
    }

    async fn verify(&self, token: &str) -> Result<RPCSessionToken, RPCErrors> {
        let mut parsed = RPCSessionToken::from_string(token)?;
        parsed.verify_by_key(&self.key)?;
        Ok(parsed)
    }

    /// As control-panel's `get_user_did`: a missing document is an error.
    async fn resolve_user_did(&self, user_id: &str) -> Result<DID, RPCErrors> {
        use crate::zone_agent::ConfigSource;
        let key = format!("users/{user_id}/doc");
        let doc = self
            .source
            .get(&key)
            .await
            .map_err(|error| RPCErrors::ReasonError(error.to_string()))?
            .ok_or_else(|| RPCErrors::KeyNotExist(key.clone()))?;
        user_did_from_doc_value(&key, &doc)
    }

    async fn zone_agent(&self, did: &DID) -> Result<Option<ZoneAgentInfo>, RPCErrors> {
        Ok(crate::owner_session::zone_agent_spec(self.source.as_ref(), did, None)
            .await?
            .map(|(_, spec)| ZoneAgentInfo {
                owner: spec.agent_doc.owner,
                allow_group: false,
            }))
    }
}

struct ConfigEnv {
    env: Env,
    source: Arc<crate::zone_agent::test_support::CountingSource>,
}

impl ConfigEnv {
    async fn new() -> Self {
        use crate::zone_agent::test_support::{agent_document, put_agent, CountingSource};
        let env = env().await;
        let source = Arc::new(CountingSource::default());
        {
            let mut config = source.config.lock().unwrap();
            put_agent(
                &mut config,
                "alice",
                &agent_document(&jarvis(), &alice()),
                true,
                json!({}),
                json!({}),
            );
            config.insert("users/bob/doc".into(), json!({"id": bob()}).to_string());
        }
        env.center.set_token_verifier(Arc::new(ConfigVerifier {
            key: DecodingKey::from_ed_components(TEST_PUBLIC_X).unwrap(),
            source: source.clone(),
        }));
        source.take_reads();
        Self { env, source }
    }

    fn set(&self, key: &str, value: Option<Value>) {
        let mut config = self.source.config.lock().unwrap();
        match value {
            Some(value) => config.insert(key.to_string(), value.to_string()),
            None => config.remove(key),
        };
    }

    /// Reads of `users/alice/doc` since the last call.
    fn owner_doc_reads(&self) -> usize {
        self.source
            .take_reads()
            .iter()
            .filter(|read| *read == "get users/alice/doc")
            .count()
    }

    /// One `notify.list` and one `msg.list_mailboxes` of the Agent's own
    /// inbox, each as its own RPC like `main.rs` serves them; the reads of
    /// the owner document per RPC.
    async fn poll_as_agent(&self) -> (Result<NotifyListResult, RPCErrors>, Result<Vec<MailboxAddress>, RPCErrors>, [usize; 2]) {
        let c = &self.env.center;
        let notifies = serve_with_request_identity(call::<NotifyListResult>(
            c,
            METHOD_NOTIFY_LIST,
            json!({}),
            agent_ctx(),
        ))
        .await;
        let notify_reads = self.owner_doc_reads();
        let mailboxes = serve_with_request_identity(c.handle_list_mailboxes(
            jarvis(),
            MailboxKind::Inbox,
            agent_ctx(),
        ))
        .await;
        (notifies, mailboxes, [notify_reads, self.owner_doc_reads()])
    }
}

#[tokio::test]
async fn agent_poll_reads_the_owner_document_once_per_rpc() {
    let e = ConfigEnv::new().await;
    let c = &e.env.center;
    let agent_spec_key = buckyos_api::agent_spec_key(
        "alice",
        &AgentId::from_agent_did(&jarvis()).unwrap(),
    );

    // The owner matches: one read per RPC (was two: the caller's account,
    // then the Agent's owner account).
    let (notifies, mailboxes, reads) = e.poll_as_agent().await;
    notifies.unwrap();
    mailboxes.unwrap();
    assert_eq!(reads, [1, 1]);

    // Without the request scope nothing is shared.
    call::<NotifyListResult>(c, METHOD_NOTIFY_LIST, json!({}), agent_ctx())
        .await
        .unwrap();
    assert_eq!(e.owner_doc_reads(), 2);

    // Ownership changes between two RPCs: the spec now names bob, who is not
    // the account it is stored under. The Agent no longer counts, so it may
    // not read its inbox as the Agent.
    let to_bob = crate::zone_agent::test_support::agent_spec(
        &crate::zone_agent::test_support::agent_document(&jarvis(), &bob()),
        "alice",
    );
    e.set(&agent_spec_key, Some(to_bob));
    let (notifies, mailboxes, reads) = e.poll_as_agent().await;
    notifies.unwrap();
    assert!(mailboxes.is_err());
    assert_eq!(reads, [1, 1]);

    // And back.
    e.set(
        &agent_spec_key,
        Some(crate::zone_agent::test_support::agent_spec(
            &crate::zone_agent::test_support::agent_document(&jarvis(), &alice()),
            "alice",
        )),
    );
    let (notifies, mailboxes, reads) = e.poll_as_agent().await;
    notifies.unwrap();
    mailboxes.unwrap();
    assert_eq!(reads, [1, 1]);

    // The account document is missing: resolving the caller fails as before,
    // and nothing else is tried.
    let alice_doc = e.source.config.lock().unwrap().remove("users/alice/doc");
    let (notifies, mailboxes, reads) = e.poll_as_agent().await;
    assert!(notifies.is_err());
    assert!(mailboxes.is_err());
    assert_eq!(reads, [1, 1]);
    e.source
        .config
        .lock()
        .unwrap()
        .insert("users/alice/doc".into(), alice_doc.unwrap());
}

#[tokio::test]
async fn agent_owner_check_and_account_lookup_share_one_read() {
    let e = ConfigEnv::new().await;
    let verifier = e.env.center.token_verifier.get();

    // Agent first: the DID it read answers the account lookup that follows.
    serve_with_request_identity(async {
        assert_eq!(verifier.agent_owner(&jarvis()).await.unwrap(), Some(alice()));
        assert_eq!(verifier.resolve_user_did("alice").await.unwrap(), alice());
    })
    .await;
    assert_eq!(e.owner_doc_reads(), 1);

    // The spec names another owner: the Agent does not count, and the
    // account itself still resolves, from the same read.
    e.set(
        &buckyos_api::agent_spec_key("alice", &AgentId::from_agent_did(&jarvis()).unwrap()),
        Some(crate::zone_agent::test_support::agent_spec(
            &crate::zone_agent::test_support::agent_document(&jarvis(), &bob()),
            "alice",
        )),
    );
    serve_with_request_identity(async {
        assert_eq!(verifier.resolve_user_did("alice").await.unwrap(), alice());
        assert_eq!(verifier.agent_owner(&jarvis()).await.unwrap(), None);
    })
    .await;
    assert_eq!(e.owner_doc_reads(), 1);

    // A missing document: the Agent does not count and the account lookup
    // is still an error; a failed read is never shared, so each reads.
    e.set(
        &buckyos_api::agent_spec_key("alice", &AgentId::from_agent_did(&jarvis()).unwrap()),
        Some(crate::zone_agent::test_support::agent_spec(
            &crate::zone_agent::test_support::agent_document(&jarvis(), &alice()),
            "alice",
        )),
    );
    e.set("users/alice/doc", None);
    serve_with_request_identity(async {
        assert_eq!(verifier.agent_owner(&jarvis()).await.unwrap(), None);
        assert!(verifier.resolve_user_did("alice").await.is_err());
    })
    .await;
    assert_eq!(e.owner_doc_reads(), 2);

    // An invalid document behaves the same.
    e.set("users/alice/doc", Some(json!({"name": "alice"})));
    serve_with_request_identity(async {
        assert!(verifier.resolve_user_did("alice").await.is_err());
        assert_eq!(verifier.agent_owner(&jarvis()).await.unwrap(), None);
    })
    .await;
    assert_eq!(e.owner_doc_reads(), 2);
}

#[tokio::test]
async fn agent_question_is_one_answerable_chat_outside_the_center() {
    let env = env().await;
    let c = &env.center;
    user_says(c, &alice(), "chat-a", next_ms()).await;
    let mut req = work_question("ask:run:call", NotifyLevel::Timely);
    req.source.as_mut().unwrap().event_type = Some("agent.question".into());
    assert!(send(c, req.clone(), app_ctx("notes", "alice")).await.is_err());
    assert_eq!(env.tasks.count(), 0);
    let mut silent = req.clone();
    silent.level = Some(NotifyLevel::Quiet);
    assert!(send(c, silent, agent_ctx()).await.is_err());
    let view = send(c, req.clone(), agent_ctx()).await.unwrap();
    assert!(get(c, &view.notify_id, app_ctx("notes", "alice")).await.is_err());
    assert!(view.home.is_none());
    let question = view.question.as_ref().unwrap();
    assert_eq!(question.session_id, "chat-a");
    let chat = record(c, &alice(), &question.record_id).await;
    assert_eq!(chat.msg_kind, MsgObjKind::Chat);
    assert_eq!(chat.state, RecipientState::Unread);
    assert_eq!(chat.msg_id.to_string(), question.msg_id);
    let replay = send(c, req, agent_ctx()).await.unwrap();
    assert_eq!(replay.question, view.question);
    assert_eq!(env.tasks.count(), 1);
    let counts: NotifySummary = call(c, METHOD_NOTIFY_SUMMARY, json!({}), user_ctx("alice")).await.unwrap();
    assert_eq!((counts.notify.open, counts.messages.unread), (0, 1));
    let center: NotifyListResult = call(c, METHOD_NOTIFY_LIST, json!({}), user_ctx("alice")).await.unwrap();
    assert!(center.items.is_empty());
    let waiting: NotifyListResult = call(c, METHOD_NOTIFY_LIST, json!({"include_questions":true}), agent_ctx()).await.unwrap();
    assert_eq!(waiting.items.len(), 1);
    c.update_record_state_internal(chat, RecipientState::Read).await.unwrap();
    assert_eq!(get(c, &view.notify_id, user_ctx("alice")).await.unwrap().status, NotifyStatus::Open);
    env.tasks.answer(view.task_id.as_ref().unwrap(), NotifyAnswer::option("pg"));
    assert_eq!(get(c, &view.notify_id, user_ctx("alice")).await.unwrap().status, NotifyStatus::Answered);
}

#[tokio::test]
async fn sn_account_notice_accepts_only_the_fixed_local_path_from_aicc() {
    let env = env().await;
    let ctx = || token("ood1", TokenPrincipalKind::System, AuthTarget::system(SystemServiceId::parse("aicc").unwrap()));
    let mut req = NotifySendReq::notice("alice", "AI Token balance used up", "BuckyOS SN", "sn-balance");
    req.category = Some(NotifyCategory::Todo);
    req.level = Some(NotifyLevel::Timely);
    req.source = Some(NotifySource {
        event_type: Some("ai.provider_balance".into()),
        link: Some(SN_ACCOUNT_APP_PATH.into()),
        ..Default::default()
    });
    assert!(send(&env.center, req.clone(), system_ctx()).await.is_err());
    for link in ["/app/settings", "/app/my-sn-account?nonce=123"] {
        let mut invalid = req.clone();
        invalid.source.as_mut().unwrap().link = Some(link.into());
        assert!(send(&env.center, invalid, ctx()).await.is_err());
    }
    let sent = send(&env.center, req, ctx()).await.unwrap();
    assert_eq!(sent.source.app_id.as_deref(), Some("system:aicc"));
    assert_eq!(sent.source.link.as_deref(), Some("/app/my-sn-account"));
}

#[tokio::test]
async fn failed_download_requires_the_terminal_task_and_replays_without_im() {
    let env = env().await;
    let c = &env.center;
    let ctx = || token("ood1", TokenPrincipalKind::System, AuthTarget::system(SystemServiceId::parse("control-panel").unwrap()));
    let seed = send(c, work_question("seed", NotifyLevel::Quiet), agent_ctx()).await.unwrap();
    let mut task = env.tasks.get(&seed.task_id.unwrap()).await.unwrap();
    task.task_id = "t-42".into();
    task.creator = ActorRef::new("alice", "system:control-panel");
    task.executor = TaskExecutor::App { app_id: "control-panel".into(), app_instance_id: None, target_id: None };
    task.schema_id = DOWNLOAD_TASK_SCHEMA_ID.into();
    task.schema_version = DOWNLOAD_TASK_SCHEMA_SERVER_VERSION;
    task.input = json!({});
    task.phase = TaskPhase::Terminal;
    task.outcome = Some(TaskOutcome::Failed);
    task.error = Some(TaskError::new("download_failed", "private URL"));
    task.completed_at = Some(1_700_000_000_000);
    let req = localized_download_notice(&task, "zh-CN").unwrap();
    assert_eq!(req.source.as_ref().unwrap().occurred_at_ms, None);
    assert!(!serde_json::to_string(&req).unwrap().contains("private URL"));
    for field in [json!({"install_task_id":"t-2"}), json!({})] {
        task.input = field;
        if task.input.get("install_task_id").is_some() { assert!(download_notice(&task).is_none()); }
    }
    let before: NotifySummary = call(c, METHOD_NOTIFY_SUMMARY, json!({}), user_ctx("alice")).await.unwrap();
    task.phase = TaskPhase::Running;
    env.tasks.tasks.lock().unwrap().insert(task.task_id.clone(), task.clone());
    assert!(send(c, req.clone(), ctx()).await.is_err());
    task.phase = TaskPhase::Terminal;
    env.tasks.tasks.lock().unwrap().insert(task.task_id.clone(), task.clone());
    let mut forged = req.clone();
    forged.to_user = "bob".into();
    assert!(send(c, forged, ctx()).await.is_err());
    let mut forged = req.clone();
    forged.source.as_mut().unwrap().link = Some("/taskcenter?taskid=t-42&taskid=t-9".into());
    assert!(send(c, forged, ctx()).await.is_err());
    let mut forged = req.clone();
    forged.source.as_mut().unwrap().occurred_at_ms = Some(1);
    assert!(send(c, forged, ctx()).await.is_err());
    assert!(send(c, req.clone(), agent_ctx()).await.is_err());
    let sent = send(c, req.clone(), ctx()).await.unwrap();
    assert_eq!(sent.delivery_mode, NotifyDeliveryMode::CenterOnly);
    assert_eq!(sent.source.link.as_deref(), Some("/taskcenter?taskid=t-42"));
    assert_eq!(sent.prompt.title.as_deref(), Some("Download failed"));
    assert_eq!(sent.source.occurred_at_ms, task.completed_at);
    let open_download = || async {
        call::<NotifyListResult>(c, METHOD_NOTIFY_LIST, json!({"status":["open"]}), user_ctx("alice"))
            .await.unwrap().items.into_iter().find(|item| item.notify_id == sent.notify_id)
    };
    assert_eq!(open_download().await.unwrap().source.occurred_at_ms, task.completed_at);
    assert!(sent.deliveries.is_empty());
    let after: NotifySummary = call(c, METHOD_NOTIFY_SUMMARY, json!({}), user_ctx("alice")).await.unwrap();
    assert_eq!(after.notify.open, before.notify.open + 1);
    assert_eq!(after.messages.unread, before.messages.unread);
    for (method, status) in [(METHOD_NOTIFY_ACK, NotifyStatus::Read), (METHOD_NOTIFY_DISMISS, NotifyStatus::Dismissed)] {
        let updated: NotifyView = call(c, method, json!({"notify_id":sent.notify_id}), user_ctx("alice")).await.unwrap();
        assert_eq!(updated.status, status);
        let replay = send(c, req.clone(), ctx()).await.unwrap();
        assert_eq!(replay.source.occurred_at_ms, task.completed_at);
        assert_eq!((replay.notify_id, replay.status), (sent.notify_id.clone(), status));
        assert!(open_download().await.is_none());
    }
    assert_eq!(env.tasks.get("t-42").await.unwrap().outcome, Some(TaskOutcome::Failed));
    task.schema_id = "notes.export/v1".into();
    task.creator = ActorRef::new("alice", "app:notes@alice");
    task.executor = TaskExecutor::App { app_id: "notes".into(), app_instance_id: None, target_id: None };
    env.tasks.tasks.lock().unwrap().insert(task.task_id.clone(), task.clone());
    let mut app_notice = req.clone();
    app_notice.idempotency_key = "task:failed:t-42:alice".into();
    app_notice.source.as_mut().unwrap().link = Some("/app/notes?taskid=t-42".into());
    assert!(send(c, app_notice.clone(), app_ctx("other", "alice")).await.is_err());
    let own = send(c, app_notice, app_ctx("notes", "alice")).await.unwrap();
    assert_eq!(own.source.app_id.as_deref(), Some("notes"));
    task.schema_id = OPENDAN_AGENT_TURN_TASK_SCHEMA_ID.into();
    task.creator = ActorRef::new("alice", "app:jarvis.test.buckyos.io@alice");
    task.schema_version = 1;
    task.input = json!({"agent_did":jarvis().to_string(),"session_id":"private","turn":3});
    task.executor = TaskExecutor::App { app_id: "jarvis.test.buckyos.io".into(), app_instance_id: None, target_id: None };
    task.error.as_mut().unwrap().detail = Some(json!({"kind":"ai_quota","refusal":"credit_insufficient"}));
    let mut interruption = localized_turn_notice(&task, "alice", "zh-CN").unwrap();
    assert_eq!(interruption.prompt.title.as_deref(), Some("任务因 AI 余额不足中断"));
    interruption.prompt.message = Some("my own words".into());
    assert!(send(c, interruption.clone(), agent_ctx()).await.is_err());
    env.tasks.tasks.lock().unwrap().insert(task.task_id.clone(), task);
    let fault = send(c, interruption, agent_ctx()).await.unwrap();
    assert!(fault.deliveries.is_empty());
    assert_eq!(fault.source.link.as_deref(), Some("/app/ai-center/credit"));
    assert_eq!(fault.prompt.title.as_deref(), Some("A task was interrupted: the AI balance is used up"), "worded for the recipient, not by the sender");
    assert!(!serde_json::to_string(&fault).unwrap().contains("my own words"));
}

#[tokio::test]
async fn a_friend_request_and_its_acceptance_each_notify_only_the_recipient() {
    let env = env().await;
    let c = &env.center;
    c.set_zone_accounts(crate::msg_center::ZoneAccounts {
        user_ids: [(alice().to_string(), "alice".into()), (bob().to_string(), "bob".into())].into(),
        ..Default::default()
    });
    let request = c.send_friend_request(&alice(), &bob(), Some("hi".into())).await.unwrap().request.unwrap();
    let received: NotifyListResult = call(c, METHOD_NOTIFY_LIST, json!({}), user_ctx("bob")).await.unwrap();
    assert_eq!(received.items.len(), 1);
    let view = &received.items[0];
    assert_eq!(view.source.event_type.as_deref(), Some("friend.request"));
    assert!(view.source.link.as_deref().unwrap().contains("&messageId="));
    let counts: NotifySummary = call(c, METHOD_NOTIFY_SUMMARY, json!({}), user_ctx("bob")).await.unwrap();
    assert_eq!((counts.notify.open, counts.messages.unread), (1, 0));
    c.respond_friend_request(&bob(), &request.request_id, FriendRequestDecision::Accept).await.unwrap();
    let result: NotifyListResult = call(c, METHOD_NOTIFY_LIST, json!({}), user_ctx("alice")).await.unwrap();
    assert_eq!(result.items.len(), 1);
    assert_eq!(result.items[0].level, NotifyLevel::Quiet);
    assert_eq!(result.items[0].source.event_type.as_deref(), Some("friend.added"));
}
