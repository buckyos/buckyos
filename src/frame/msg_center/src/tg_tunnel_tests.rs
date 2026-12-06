use super::*;
use crate::msg_box_db::MsgBoxDbMgr;
use crate::msg_center::MessageCenter;
use buckyos_api::{
    DeliveryEnvelope, DeliveryRecord, DeliverySnapshot, DeliveryState, MsgCenterHandler,
    RdbBackend, TransportKind,
};
use ndn_lib::{MsgContent, MsgContentFormat, MsgObjKind, MsgObject, NamedObject, ObjId};
use serde_json::json;
use tempfile::tempdir;

#[test]
fn telegram_attachment_names_keep_their_language_and_follow_the_file_name_rules() {
    assert_eq!(
        BotApiTgGateway::sanitize_file_name("季度报告 2026.pdf"),
        "季度报告 2026.pdf"
    );
    assert_eq!(
        BotApiTgGateway::sanitize_file_name("議事録_第3回.docx"),
        "議事録_第3回.docx"
    );
    assert_eq!(
        BotApiTgGateway::sanitize_file_name("plan: v2?.txt"),
        "plan_ v2_.txt"
    );
    assert_eq!(
        BotApiTgGateway::sanitize_file_name("../secret"),
        ".._secret"
    );
    assert_eq!(BotApiTgGateway::sanitize_file_name("CON.jpg"), "CON_.jpg");
    assert_eq!(
        BotApiTgGateway::sanitize_file_name("Cafe\u{301}.png"),
        "Caf\u{e9}.png"
    );
    // No name of its own: the caller falls back to tg-<kind>-<message>.<ext>.
    assert_eq!(BotApiTgGateway::sanitize_file_name("  "), "");
}

#[tokio::test]
async fn telegram_entity_parse_error_downgrades_markdown_to_plain_text() {
    let text = "*   **整体氛围**：整张图片给人一种险峻而宏大的感觉。";
    let attempts = Arc::new(std::sync::Mutex::new(Vec::new()));
    let result = with_tg_plain_fallback(resolve_tg_parse_mode(None), {
        let attempts = attempts.clone();
        move |parse_mode| {
            attempts.lock().unwrap().push(parse_mode.clone());
            let result = if parse_mode.is_some() {
                Err(anyhow::anyhow!(
                    "telegram bot api sendMessage failed: Bad Request: can't parse entities: Can't find end of the entity starting at byte offset 930"
                ))
            } else {
                Ok(text.to_string())
            };
            std::future::ready(result)
        }
    })
    .await
    .expect("plain text fallback should succeed");

    assert_eq!(result, text);
    assert_eq!(
        attempts.lock().unwrap().as_slice(),
        &[Some("Markdown".to_string()), None]
    );
}

#[test]
fn telegram_non_format_error_keeps_normal_delivery_failure() {
    let error = anyhow::anyhow!("telegram bot api sendMessage failed: Unauthorized");
    assert!(!should_fallback_tg_plain(Some("Markdown"), &error));
    assert!(!should_fallback_tg_plain(
        None,
        &anyhow::anyhow!("can't parse entities")
    ));
}

/// Records every platform call; edits answer from a scripted queue
/// (default: edited), sends get numeric Telegram-like message ids.
#[derive(Default)]
struct ScriptedTgGateway {
    seq: AtomicU64,
    operations: Mutex<Vec<String>>,
    edit_results: Mutex<std::collections::VecDeque<Result<TgEditOutcome, String>>>,
    send_failures: AtomicU64,
}

impl ScriptedTgGateway {
    async fn script_edit(&self, result: Result<TgEditOutcome, String>) {
        self.edit_results.lock().await.push_back(result);
    }

    async fn operations(&self) -> Vec<String> {
        self.operations.lock().await.clone()
    }
}

#[async_trait]
impl TgGateway for ScriptedTgGateway {
    async fn start(&self, _bindings: &[TgBotBinding]) -> AnyResult<()> {
        Ok(())
    }

    async fn stop(&self) -> AnyResult<()> {
        Ok(())
    }

    async fn send(&self, envelope: TgEgressEnvelope) -> AnyResult<DeliveryReportResult> {
        if self.send_failures.load(Ordering::SeqCst) > 0 {
            self.send_failures.fetch_sub(1, Ordering::SeqCst);
            bail!("scripted send failure");
        }
        let text = TgMessageConverter::extract_caption_from_envelope(&envelope);
        self.operations.lock().await.push(format!(
            "send:{}:{}",
            text,
            envelope.attachments.len()
        ));
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 101;
        Ok(DeliveryReportResult {
            ok: true,
            external_msg_id: Some(seq.to_string()),
            delivered_at_ms: Some(TgTunnel::now_ms()),
            ..Default::default()
        })
    }

    async fn edit(
        &self,
        envelope: TgEgressEnvelope,
        message_id: String,
    ) -> AnyResult<TgEditOutcome> {
        let text = TgMessageConverter::extract_caption_from_envelope(&envelope);
        self.operations
            .lock()
            .await
            .push(format!("edit:{}:{}", message_id, text));
        match self.edit_results.lock().await.pop_front() {
            Some(Ok(outcome)) => Ok(outcome),
            Some(Err(error)) => bail!(error),
            None => Ok(TgEditOutcome::Edited),
        }
    }
}

async fn new_msg_center() -> (MessageCenter, tempfile::TempDir) {
    let tmp = tempdir().unwrap();
    let db_path = tmp.path().join("msg-center.db");
    let db_path = db_path.to_string_lossy().replace('\\', "/");
    let conn = format!("sqlite:///{}?mode=rwc", db_path);
    let cfg = buckyos_api::msg_center_default_rdb_instance_config();
    let schema = cfg.schema.get(&RdbBackend::Sqlite).cloned();
    let db = MsgBoxDbMgr::open(&conn, RdbBackend::Sqlite, schema.as_deref())
        .await
        .unwrap();
    let center = MessageCenter::open_with_db(db).await.unwrap();
    (center, tmp)
}

fn new_tunnel() -> TgTunnel {
    let mut cfg = TgTunnelConfig::new(DID::new("bns", "tg-test"));
    cfg.supports_ingress = false;
    TgTunnel::new(cfg)
}

#[tokio::test]
async fn bot_api_offset_uses_internal_cursor_state() {
    let (center, _tmp) = new_msg_center().await;
    let owner = DID::new("bns", "alice");
    let bot_account_id = "@alice_bot";
    let tunnel_instance_id = "default";
    let tunnel_key =
        BotApiTgGateway::bot_api_cursor_tunnel_key(&owner, bot_account_id, tunnel_instance_id);
    center
        .handle_update_ui_session_state(
            tunnel_key.clone(),
            TG_BOT_API_OFFSET_CURSOR_KEY.to_string(),
            json!("not-an-offset"),
            RPCContext::default(),
        )
        .await
        .unwrap();

    let handler: Arc<dyn TunnelIngressHandler> = Arc::new(center.clone());
    let offset = BotApiTgGateway::load_bot_api_offset(
        &handler,
        &owner,
        bot_account_id,
        tunnel_instance_id,
    )
    .await
    .unwrap();
    assert_eq!(offset, 0);

    center
        .handle_update_tunnel_cursor(
            tunnel_key.clone(),
            TG_BOT_API_OFFSET_CURSOR_KEY.to_string(),
            json!("not-an-offset"),
            RPCContext::default(),
        )
        .await
        .unwrap();
    let error = BotApiTgGateway::load_bot_api_offset(
        &handler,
        &owner,
        bot_account_id,
        tunnel_instance_id,
    )
    .await
    .unwrap_err();
    assert!(error
        .to_string()
        .contains("invalid telegram bot api offset"));

    handler
        .handle_update_tunnel_cursor(
            tunnel_key,
            TG_BOT_API_OFFSET_CURSOR_KEY.to_string(),
            json!(-1),
            RPCContext::default(),
        )
        .await
        .unwrap();
    let error = BotApiTgGateway::load_bot_api_offset(
        &handler,
        &owner,
        bot_account_id,
        tunnel_instance_id,
    )
    .await
    .unwrap_err();
    assert!(error
        .to_string()
        .contains("invalid telegram bot api offset"));

    BotApiTgGateway::persist_bot_api_offset(
        &handler,
        &owner,
        bot_account_id,
        tunnel_instance_id,
        42,
    )
    .await
    .unwrap();
    let offset = BotApiTgGateway::load_bot_api_offset(
        &handler,
        &owner,
        bot_account_id,
        tunnel_instance_id,
    )
    .await
    .unwrap();
    assert_eq!(offset, 42);
}

fn build_record(
    transport_did: DID,
    from: DID,
    to: Vec<DID>,
    kind: MsgObjKind,
    route_chat_id: Option<&str>,
) -> DeliveryRecordWithObject {
    let mut msg = MsgObject {
        from,
        to,
        kind,
        content: MsgContent {
            format: Some(MsgContentFormat::TextPlain),
            content: "hello".to_string(),
            ..Default::default()
        },
        created_at_ms: 1,
        ..Default::default()
    };
    msg.to_session = Some("thread-a".to_string());
    let msg_id = msg.gen_obj_id().0;

    let target_did = msg.to.first().cloned().unwrap_or_else(|| msg.from.clone());
    let tunnel_instance_id = transport_did.id.clone();
    let record = DeliveryRecord {
        delivery_id: format!("tg-{}", msg_id.to_string()),
        envelope: DeliveryEnvelope {
            msg_id: msg_id.clone(),
            target_did,
            transport_did,
            transport: TransportKind::Tunnel {
                platform: TELEGRAM_PLATFORM.to_string(),
                tunnel_instance_id,
            },
            address: route_chat_id.map(|value| DeliverySnapshot {
                platform: Some(TELEGRAM_PLATFORM.to_string()),
                chat_id: Some(value.to_string()),
                ..Default::default()
            }),
        },
        state: DeliveryState::Wait,
        attempts: 0,
        next_retry_at_ms: None,
        external_msg_id: None,
        delivered_at_ms: None,
        last_error: None,
        created_at_ms: 1,
        updated_at_ms: 1,
    };

    DeliveryRecordWithObject {
        record,
        msg: Some(msg),
    }
}

#[tokio::test]
async fn binding_can_only_be_changed_before_start() {
    let tunnel = new_tunnel();
    let owner = DID::new("bns", "alice");

    tunnel
        .bind_bot_simple(
            owner.clone(),
            "@alice_bot".to_string(),
            Some("ALICE_BOT_TOKEN".to_string()),
        )
        .unwrap();
    assert!(tunnel.get_binding(&owner).unwrap().is_some());

    tunnel.start().await.unwrap();
    let bind_err = tunnel
        .bind_bot_simple(DID::new("bns", "bob"), "@bob_bot".to_string(), None)
        .unwrap_err();
    assert!(bind_err
        .to_string()
        .contains("cannot bind_bot when tg tunnel is running"));

    tunnel.stop().await.unwrap();
    let removed = tunnel.unbind_bot(&owner).unwrap();
    assert!(removed.is_some());
}

#[test]
fn bot_api_account_id_is_raw_id_and_profile_hint_has_account_type() {
    assert_eq!(BotApiTgGateway::chat_account_id("user", 12345), "12345");
    assert_eq!(
        BotApiTgGateway::chat_account_id("group", -10012345),
        "-10012345"
    );

    let hint = BotApiTgGateway::profile_hint(
        "channel",
        -10012345,
        Some("Ops"),
        Some("ops_channel"),
        "@xiaobai_bot",
        Some("tg-main"),
    );

    assert_eq!(hint["account_type"], "channel");
    assert_eq!(hint["chat_type"], "channel");
    assert_eq!(hint["chat_id"], -10012345);
    assert_eq!(hint["tunnel_instance_id"], "tg-main");
}

#[tokio::test]
async fn send_uses_from_did_for_group_message() {
    let tunnel = new_tunnel();
    let agent_did = DID::new("bns", "agent-a");

    tunnel
        .bind_bot_simple(
            agent_did.clone(),
            "@agent_bot".to_string(),
            Some("AGENT_BOT_TOKEN".to_string()),
        )
        .unwrap();

    tunnel.start().await.unwrap();

    let record = build_record(
        tunnel.transport_did(),
        agent_did,
        vec![DID::new("bns", "group-a")],
        MsgObjKind::GroupMsg,
        Some("route-chat-1"),
    );
    let report = tunnel.execute_delivery(record).await.unwrap();

    assert!(report.ok);
    assert!(report.external_msg_id.is_some());
    assert!(report.delivered_at_ms.is_some());

    tunnel.stop().await.unwrap();
}

const EDIT_TUNNEL_INSTANCE: &str = "tg-edit-tunnel";

struct EditFixture {
    center: MessageCenter,
    gateway: Arc<ScriptedTgGateway>,
    tunnel: TgTunnel,
    agent: DID,
    target: DID,
    _tmp: tempfile::TempDir,
}

async fn start_edit_tunnel(
    center: &MessageCenter,
    gateway: Arc<ScriptedTgGateway>,
) -> TgTunnel {
    let mut cfg = TgTunnelConfig::new(DID::new("bns", "tg-edit-test"));
    cfg.tunnel_instance_id = EDIT_TUNNEL_INSTANCE.to_string();
    cfg.supports_ingress = false;
    let tunnel = TgTunnel::with_gateway(cfg, gateway);
    tunnel
        .bind_msg_center_handler(Arc::new(center.clone()))
        .unwrap();
    tunnel
        .bind_bot_simple(
            DID::new("bns", "agent-edit"),
            "@agent_bot".to_string(),
            None,
        )
        .unwrap();
    tunnel.start().await.unwrap();
    tunnel
}

async fn edit_fixture() -> EditFixture {
    let (center, tmp) = new_msg_center().await;
    let gateway = Arc::new(ScriptedTgGateway::default());
    let tunnel = start_edit_tunnel(&center, gateway.clone()).await;
    center
        .register_tunnel(
            EDIT_TUNNEL_INSTANCE.to_string(),
            tunnel.transport_did(),
            TELEGRAM_PLATFORM.to_string(),
        )
        .unwrap();
    EditFixture {
        center,
        gateway,
        tunnel,
        agent: DID::new("bns", "agent-edit"),
        target: DID::new("msgtunnel", &format!("777.user.{}", EDIT_TUNNEL_INSTANCE)),
        _tmp: tmp,
    }
}

impl EditFixture {
    fn message(&self, text: &str, edits: Option<&ObjId>) -> MsgObject {
        MsgObject {
            from: self.agent.clone(),
            to: vec![self.target.clone()],
            kind: MsgObjKind::Chat,
            relates_to: edits
                .map(|target| ndn_lib::MsgRelation::new(MsgRelType::Edit, target.clone())),
            content: MsgContent {
                format: Some(MsgContentFormat::TextPlain),
                content: text.to_string(),
                ..Default::default()
            },
            created_at_ms: 1,
            ..Default::default()
        }
    }

    /// post_send + take the delivery from the queue, as the pump does.
    async fn enqueue(&self, msg: &MsgObject) -> DeliveryRecordWithObject {
        let posted = self
            .center
            .handle_post_send(msg.clone(), None, RPCContext::default())
            .await
            .unwrap();
        assert!(posted.ok, "post_send rejected: {:?}", posted.reason);
        let record = self
            .center
            .handle_get_delivery(
                posted.deliveries[0].delivery_id.clone(),
                RPCContext::default(),
            )
            .await
            .unwrap()
            .unwrap();
        DeliveryRecordWithObject {
            record,
            msg: Some(msg.clone()),
        }
    }

    async fn report(
        &self,
        record: &DeliveryRecordWithObject,
        report: DeliveryReportResult,
    ) -> DeliveryRecord {
        self.center
            .handle_report_delivery(
                record.record.delivery_id.clone(),
                report,
                RPCContext::default(),
            )
            .await
            .unwrap()
    }

    /// Deliver the placeholder; returns its ObjId (Telegram message "101").
    async fn deliver_original(&self) -> ObjId {
        let original = self.message("working...", None);
        let record = self.enqueue(&original).await;
        let report = self.tunnel.execute_delivery(record.clone()).await.unwrap();
        assert_eq!(report.external_msg_id.as_deref(), Some("101"));
        self.report(&record, report).await;
        original.gen_obj_id().0
    }
}

#[test]
fn telegram_edit_errors_are_classified_by_what_telegram_answered() {
    assert_eq!(
        classify_tg_edit_error(
            Some(400),
            "Bad Request: message is not modified: specified new message content is exactly the same"
        ),
        Some(TgEditOutcome::Edited)
    );
    assert_eq!(
        classify_tg_edit_error(Some(400), "MESSAGE_NOT_MODIFIED"),
        Some(TgEditOutcome::Edited)
    );
    assert_eq!(
        classify_tg_edit_error(Some(400), "Bad Request: message can't be edited"),
        Some(TgEditOutcome::Rejected(EditFailure::WindowExpired))
    );
    assert_eq!(
        classify_tg_edit_error(Some(400), "Bad Request: message to edit not found"),
        Some(TgEditOutcome::Rejected(EditFailure::OriginalMissing))
    );
    assert!(matches!(
        classify_tg_edit_error(Some(400), "Bad Request: MESSAGE_TOO_LONG"),
        Some(TgEditOutcome::Rejected(EditFailure::NotReplaceable(_)))
    ));
    assert_eq!(classify_tg_edit_error(Some(429), "Too Many Requests"), None);
    assert_eq!(classify_tg_edit_error(Some(502), "Bad Gateway"), None);
    assert_eq!(classify_tg_edit_error(None, "connection reset"), None);
}

#[tokio::test]
async fn edit_calls_the_edit_api_with_the_stored_external_id() {
    let fx = edit_fixture().await;
    let original = fx.deliver_original().await;

    let edit = fx.message("final answer", Some(&original));
    let record = fx.enqueue(&edit).await;
    let report = fx.tunnel.execute_delivery(record.clone()).await.unwrap();
    assert!(report.ok);
    assert_eq!(report.external_msg_id.as_deref(), Some("101"));
    let stored = fx.report(&record, report).await;
    assert_eq!(stored.state, DeliveryState::Sent);

    assert_eq!(
        fx.gateway.operations().await,
        vec!["send:working...:0", "edit:101:final answer"]
    );
}

#[tokio::test]
async fn edit_whose_ack_was_lost_is_retried_as_an_edit_never_as_a_new_message() {
    let fx = edit_fixture().await;
    let original = fx.deliver_original().await;
    let edit = fx.message("final answer", Some(&original));
    let record = fx.enqueue(&edit).await;

    // Telegram applied the edit but the answer never arrived.
    fx.gateway
        .script_edit(Err("connection reset".to_string()))
        .await;
    assert!(fx.tunnel.execute_delivery(record.clone()).await.is_err());
    // The retry is answered "message is not modified", i.e. `Edited`.
    let report = fx.tunnel.execute_delivery(record.clone()).await.unwrap();
    assert!(report.ok);
    assert_eq!(report.external_msg_id.as_deref(), Some("101"));

    assert_eq!(
        fx.gateway.operations().await,
        vec![
            "send:working...:0",
            "edit:101:final answer",
            "edit:101:final answer"
        ]
    );
}

#[tokio::test]
async fn rejected_edit_falls_back_to_one_ordinary_message_exactly_once() {
    let fx = edit_fixture().await;
    let original = fx.deliver_original().await;
    let edit = fx.message("final answer", Some(&original));
    let record = fx.enqueue(&edit).await;

    fx.gateway
        .script_edit(Ok(TgEditOutcome::Rejected(EditFailure::WindowExpired)))
        .await;
    // The fallback send fails once: the retry must not edit again.
    fx.gateway.send_failures.store(1, Ordering::SeqCst);
    assert!(fx.tunnel.execute_delivery(record.clone()).await.is_err());
    let report = fx.tunnel.execute_delivery(record.clone()).await.unwrap();
    assert!(report.ok);
    assert_eq!(report.external_msg_id.as_deref(), Some("102"));

    // The report is lost and msg-center restarts the tunnel: the queue
    // hands out the same delivery again.
    fx.tunnel.stop().await.unwrap();
    let restarted = start_edit_tunnel(&fx.center, fx.gateway.clone()).await;
    let again = restarted.execute_delivery(record.clone()).await.unwrap();
    assert!(again.ok);
    assert_eq!(again.external_msg_id.as_deref(), Some("102"));

    assert_eq!(
        fx.gateway.operations().await,
        vec![
            "send:working...:0",
            "edit:101:final answer",
            "send:final answer:0"
        ]
    );
}

#[tokio::test]
async fn edit_with_attachment_updates_text_in_place_and_sends_the_file_once() {
    let fx = edit_fixture().await;
    let original = fx.deliver_original().await;
    let mut edit = fx.message("final answer", Some(&original));
    edit.meta.insert(
        "telegram".to_string(),
        json!({ "attachments": [{ "obj_id": original.to_string(), "file_name": "report.pdf" }] }),
    );
    let record = fx.enqueue(&edit).await;

    let report = fx.tunnel.execute_delivery(record.clone()).await.unwrap();
    assert!(report.ok);
    assert_eq!(report.external_msg_id.as_deref(), Some("102"));
    let again = fx.tunnel.execute_delivery(record.clone()).await.unwrap();
    assert_eq!(again.external_msg_id.as_deref(), Some("102"));

    assert_eq!(
        fx.gateway.operations().await,
        vec!["send:working...:0", "edit:101:final answer", "send::1"]
    );
}

#[tokio::test]
async fn edit_waits_for_a_pending_original_and_falls_back_when_it_never_arrived() {
    let fx = edit_fixture().await;
    let original = fx.message("working...", None);
    let original_record = fx.enqueue(&original).await;
    let edit = fx.message("final answer", Some(&original.gen_obj_id().0));
    let record = fx.enqueue(&edit).await;

    let report = fx.tunnel.execute_delivery(record.clone()).await.unwrap();
    assert!(!report.ok);
    assert_eq!(report.retryable, Some(true));
    assert_eq!(
        report.error_code.as_deref(),
        Some(TG_EDIT_ORIGINAL_PENDING_CODE)
    );
    assert!(fx.gateway.operations().await.is_empty());

    // The placeholder is given up: the final answer still has to arrive.
    let dead = fx
        .report(
            &original_record,
            DeliveryReportResult {
                ok: false,
                retryable: Some(false),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(dead.state, DeliveryState::Dead);
    let report = fx.tunnel.execute_delivery(record.clone()).await.unwrap();
    assert!(report.ok);
    assert_eq!(fx.gateway.operations().await, vec!["send:final answer:0"]);
}

struct AgentOwnerVerifier {
    agent: DID,
    owner: DID,
}

#[async_trait]
impl crate::owner_session::SessionTokenVerifier for AgentOwnerVerifier {
    async fn verify(&self, _token: &str) -> Result<kRPC::RPCSessionToken, kRPC::RPCErrors> {
        Err(kRPC::RPCErrors::NoPermission(
            "no tokens in this test".into(),
        ))
    }

    async fn resolve_user_did(&self, user_id: &str) -> Result<DID, kRPC::RPCErrors> {
        Err(kRPC::RPCErrors::KeyNotExist(user_id.to_string()))
    }

    async fn zone_agent(
        &self,
        did: &DID,
    ) -> Result<Option<crate::owner_session::ZoneAgentInfo>, kRPC::RPCErrors> {
        Ok(
            (did == &self.agent).then(|| crate::owner_session::ZoneAgentInfo {
                owner: self.owner.clone(),
                allow_group: false,
            }),
        )
    }
}

#[tokio::test]
async fn private_chat_from_the_owners_telegram_account_speaks_for_the_owner() {
    let (center, _tmp) = new_msg_center().await;
    let agent = DID::new("web", "xiaobai.test.buckyos.io");
    let owner = DID::new("web", "alice.test.buckyos.io");
    center.set_token_verifier(Arc::new(AgentOwnerVerifier {
        agent: agent.clone(),
        owner: owner.clone(),
    }));
    center
        .upsert_zone_user_contacts(
            vec![crate::contact_mgr::ZoneUserContactSeed {
                avatar: None,
                did: owner.clone(),
                name: "Alice".into(),
                note: None,
                bindings: vec![buckyos_api::AccountBinding {
                    platform: TELEGRAM_PLATFORM.into(),
                    account_id: "10001".into(),
                    display_id: "10001".into(),
                    tunnel_instance_id: "telegram-default-tunnel".into(),
                    account_type: String::new(),
                    endpoint_did: None,
                    last_active_at: 0,
                    meta: HashMap::new(),
                }],
                tags: vec![],
            }],
            Some(agent.clone()),
        )
        .await
        .unwrap();
    let handler: Arc<dyn TunnelIngressHandler> = Arc::new(center.clone());
    assert_eq!(
        private_chat_principal(&handler, &agent, "10001").await,
        Some(owner.clone())
    );
    assert_eq!(
        private_chat_principal(&handler, &agent, "20002").await,
        None
    );
    assert_eq!(
        private_chat_principal(&handler, &DID::new("web", "other.test.buckyos.io"), "10001")
            .await,
        None
    );

    let http = HttpClient::new();
    for (message_id, sender) in [(1, 10001), (2, 20002)] {
        let message: TgBotApiMessage = serde_json::from_value(json!({
            "message_id": message_id,
            "date": 1,
            "chat": {"id": sender, "type": "private", "first_name": "U"},
            "from": {"id": sender, "first_name": "U"},
            "text": "hello"
        }))
        .unwrap();
        BotApiTgGateway::dispatch_incoming_message(
            &http,
            "token",
            handler.clone(),
            agent.clone(),
            "@xiaobai_bot".into(),
            Some(DID::new("bns", "tg-test")),
            Some("tg-main".into()),
            message,
        )
        .await
        .unwrap();
    }

    let records = |chat_id: i64, kind: buckyos_api::MailboxKind| {
        let center = center.clone();
        let mailbox = buckyos_api::MailboxAddress::new(
            agent.clone(),
            Some(build_telegram_ui_session_id("@xiaobai_bot", chat_id)),
        )
        .unwrap();
        async move {
            center
                .handle_peek_box(mailbox, kind, None, None, None, RPCContext::default())
                .await
                .unwrap()
        }
    };
    let principal = |record: &buckyos_api::MailboxRecordWithObject| {
        record
            .record
            .ingress
            .as_ref()
            .and_then(|ingress| ingress.extra.as_ref())
            .and_then(|extra| extra.get(INGRESS_PRINCIPAL_KEY))
            .cloned()
    };
    let from_owner = records(10001, buckyos_api::MailboxKind::Inbox).await;
    assert_eq!(from_owner.len(), 1);
    assert_eq!(from_owner[0].record.from.method, "msgtunnel");
    assert_eq!(principal(&from_owner[0]), Some(json!(owner.to_string())));
    assert!(records(20002, buckyos_api::MailboxKind::Inbox)
        .await
        .is_empty());
    let from_stranger = records(20002, buckyos_api::MailboxKind::RequestBox).await;
    assert_eq!(from_stranger.len(), 1);
    assert_eq!(principal(&from_stranger[0]), None);
}

#[tokio::test]
async fn telegram_declares_text_only_edit_capability() {
    let capability = new_tunnel().edit_capability();
    assert!(capability.supported);
    assert!(capability.text_only);
    assert_eq!(capability.edit_window_ms, None);
}

#[tokio::test]
async fn send_fails_when_sender_binding_is_missing() {
    let tunnel = new_tunnel();
    let sender = DID::new("bns", "no-binding");
    let record = build_record(
        tunnel.transport_did(),
        sender,
        vec![DID::new("bns", "receiver")],
        MsgObjKind::Chat,
        None,
    );

    tunnel.start().await.unwrap();
    let err = tunnel.execute_delivery(record).await.unwrap_err();
    assert!(err
        .to_string()
        .contains("missing tg bot binding for did:bns:no-binding"));
    tunnel.stop().await.unwrap();
}

#[tokio::test]
async fn managed_task_stop_signals_and_awaits_task_exit() {
    let (stop_observed_tx, stop_observed_rx) = oneshot::channel();
    let (stop_tx, mut stop_rx) = oneshot::channel();
    let task = ManagedTask::new(
        stop_tx,
        tokio::spawn(async move {
            let _ = (&mut stop_rx).await;
            let _ = stop_observed_tx.send(());
        }),
    );

    task.stop("test-managed-task").await;
    stop_observed_rx.await.unwrap();
}

// 测试方式：
// 1. 填入 TG_TEST_BOT_TOKEN 常量
// 2. 设置 BUCKYOS_TG_API_ID / BUCKYOS_TG_API_HASH（环境变量）
// 3. 运行: cargo test -p msg_center tg_tunnel::tests::grammers_gateway_can_sign_in_with_constant_token -- --ignored --nocapture
#[tokio::test]
#[ignore = "requires valid telegram credentials and network"]
async fn grammers_gateway_can_sign_in_with_constant_token() {
    const TG_TEST_BOT_TOKEN: &str = "";
    if TG_TEST_BOT_TOKEN.trim().is_empty() {
        panic!("set TG_TEST_BOT_TOKEN constant before running this test");
    }

    let cfg = GrammersTgGatewayConfig {
        api_id: std::env::var("BUCKYOS_TG_API_ID")
            .unwrap()
            .trim()
            .parse()
            .unwrap(),
        api_hash: std::env::var("BUCKYOS_TG_API_HASH").unwrap(),
        session_dir: std::env::temp_dir().join("buckyos-tg-live-test"),
        transport_did: None,
        tunnel_instance_id: None,
    };
    let gateway = GrammersTgGateway::new(cfg);

    let mut extra = HashMap::new();
    extra.insert(
        TG_BINDING_EXTRA_BOT_TOKEN.to_string(),
        TG_TEST_BOT_TOKEN.to_string(),
    );
    let binding = TgBotBinding {
        owner_did: DID::new("bns", "tg-live-test-owner"),
        bot_account_id: "@tg_live_test_bot".to_string(),
        bot_token_env_key: None,
        extra,
    };

    gateway.start(std::slice::from_ref(&binding)).await.unwrap();
    let send_err = gateway
        .send(TgEgressEnvelope {
            sender_did: binding.owner_did.clone(),
            bot_account_id: binding.bot_account_id.clone(),
            chat_id: None,
            text: Some("health-check".to_string()),
            attachments: Vec::new(),
            payload: json!({}),
            record_id: "rt-live-check".to_string(),
            parse_mode: None,
        })
        .await
        .unwrap_err();
    assert!(send_err.to_string().contains("chat_id is required"));
    gateway.stop().await.unwrap();
}
