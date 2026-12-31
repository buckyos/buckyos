//! UI sessions and the message tunnel: every inbox of the agent in
//! msg-center is bound to one UI session. Messages enter through the
//! session's input queue (the bridge here is the inbox's only consumer);
//! replies leave along the same conversation through the outbound sink.
//!
//! The binding is not stored anywhere of its own: the registry entry of a
//! UI session carries the inbox address as its `route_key`, and the current
//! session of an inbox is the latest unfinished one with that key.
//!
//! Only the owner's messages reach a session; in a group those one of the
//! owner's conditions lets through (`libopendan::group_trigger`; by default
//! the owner's mention of the agent), and only while the owner allows group
//! chat. Anything else is marked read and nothing more. A group request
//! takes the group's latest read messages along as context
//! (`delivery.context`): their speakers are kept, they carry no request of
//! their own.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use buckyos_api::{
    AgentSettings, GroupChatSettings, MailboxAddress, MailboxKind, MailboxRecordWithObject, MsgCenterClient, MsgEditCapability,
    PostSendResult, RecipientState, SessionMemoryMode,
};
use libopendan::api::create_session;
use libopendan::bridge::{
    context_msg_record, outbound_base, record_sender, route_msg_record, MsgBridgeCtx,
    MsgBridgeOutput, OutboundRecord, SlashCommand,
};
use libopendan::channel::{InputChannelFactory, Waker};
use libopendan::group_trigger::{
    GroupTrigger, MessageConditions, RecentMessage, TriggerInput, TriggerVerdict,
};
use libopendan::host::Supervisor;
use libopendan::protocol::*;
use libopendan::runner::{compose_reply, ObjectStore, OutboundSink, SendResult, TurnReply};
use libopendan::state::AgentStateClient;
use libopendan::{OpenDanError, SessionTemplate};
use name_lib::DID;
use ndn_lib::{MsgObjKind, MsgObject};
use serde::Serialize;
use serde_json::{json, Value};

use crate::browser::BrowserModule;
use crate::config::{AgentConfig, ON_MSG_CHAT, ON_MSG_GROUP};
use crate::records::{self, AgentRecords};

/// What the tunnel needs from msg-center.
#[async_trait]
pub trait MailService: Send + Sync {
    async fn list_inboxes(&self, owner: &DID) -> Result<Vec<MailboxAddress>, String>;
    /// The oldest unread record of `mailbox`, without locking it: `Reading`
    /// has no lease, a consumer that died would leave the record stuck.
    async fn next_unread(&self, mailbox: &MailboxAddress)
        -> Result<Option<MailboxRecordWithObject>, String>;
    async fn mark_read(&self, record_id: &str) -> Result<(), String>;
    /// The latest `limit` read records of `mailbox`, oldest first.
    async fn recent_read(
        &self,
        mailbox: &MailboxAddress,
        limit: usize,
    ) -> Result<Vec<MailboxRecordWithObject>, String>;
    async fn post_send(&self, msg: MsgObject, key: &str) -> Result<PostSendResult, String>;
    /// How the owner's session `session_id` uses memory (the owner chose it
    /// when the session was created).
    async fn memory_mode(&self, owner: &DID, session_id: &str) -> Result<SessionMemoryMode, String>;
    /// Who sent the message `msg_id`.
    async fn sender_of(&self, msg_id: &ndn_lib::ObjId) -> Result<Option<DID>, String>;
    /// Whether a message on the envelope `msg` could later be replaced in
    /// place at every target it would be delivered to.
    async fn edit_capability(&self, msg: MsgObject) -> Result<MsgEditCapability, String>;
}

/// Speech recognition for the voice notes of a conversation.
#[async_trait]
pub trait SpeechService: Send + Sync {
    /// What is said in `recording`; `None` when no words were heard.
    /// `trace`: the message the recording came with, for the usage record.
    async fn transcribe(&self, recording: &ndn_lib::ObjId, trace: &str) -> Result<Option<String>, SpeechError>;
}

/// Why speech recognition gave no words.
#[derive(Debug, Clone)]
pub enum SpeechError {
    /// No model of the Zone serves speech recognition: the session cannot
    /// listen either.
    NoModel(String),
    Failed(String),
}

impl std::fmt::Display for SpeechError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SpeechError::NoModel(e) | SpeechError::Failed(e) => f.write_str(e),
        }
    }
}

impl From<String> for SpeechError {
    fn from(e: String) -> Self {
        SpeechError::Failed(e)
    }
}

/// What the host made of a voice note before delivery.
#[derive(Debug, Clone, Default)]
struct Hearing {
    transcript: Option<String>,
    untranscribed: Option<Untranscribed>,
}

/// The zone's AICC (`audio.asr`), as this process's app.
pub struct ZoneSpeechService;

#[async_trait]
impl SpeechService for ZoneSpeechService {
    async fn transcribe(&self, recording: &ndn_lib::ObjId, trace: &str) -> Result<Option<String>, SpeechError> {
        let client = buckyos_api::get_buckyos_api_runtime()
            .map_err(|e| e.to_string())?
            .get_aicc_client()
            .await
            .map_err(|e| e.to_string())?;
        let model = client
            .route_resolve(buckyos_api::RouteResolveRequest::new(
                buckyos_api::ApiType::AudioSpeechRecognition,
                buckyos_api::ai_methods::AUDIO_ASR,
            ))
            .await
            .map_err(|e| {
                let text = format!("route.resolve audio.asr: {e}");
                match buckyos_api::AiccError::from_krpc_error(&e).map(|a| a.code) {
                    Some(buckyos_api::AiccErrorCode::NoCandidateModel) => SpeechError::NoModel(text),
                    _ => SpeechError::Failed(text),
                }
            })?
            .selected_exact_model;
        let mut request = buckyos_api::AudioSpeechRecognitionRequest::new(
            model,
            buckyos_api::ResourceRef::named_object(recording.clone()),
        );
        request.trace_id = Some(trace.to_string());
        let response = client
            .audio_speech_recognition(request)
            .await
            .map_err(|e| format!("audio.asr: {e}"))?;
        match response.status {
            buckyos_api::AiMethodStatus::Succeeded => {
                let text = match response.text.filter(|t| !t.trim().is_empty()) {
                    Some(text) => text,
                    None => response
                        .segments
                        .iter()
                        .map(|s| s.text.trim())
                        .filter(|t| !t.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n"),
                };
                Ok(Some(text.trim().to_string()).filter(|t| !t.is_empty()))
            }
            buckyos_api::AiMethodStatus::Failed => Err(format!(
                "audio.asr failed: {}",
                response
                    .error
                    .as_ref()
                    .and_then(|e| serde_json::to_string(e).ok())
                    .unwrap_or_default()
            )
            .into()),
            // A voice note is answered now or by the session itself.
            buckyos_api::AiMethodStatus::Running => {
                Err(format!("audio.asr went on as task {}", response.task_id).into())
            }
        }
    }
}

/// msg-center of the zone this process runs in. The client is taken from
/// the runtime for every call: the process's session token is renewed.
pub struct ZoneMailService;

impl ZoneMailService {
    async fn client() -> Result<MsgCenterClient, String> {
        let runtime = buckyos_api::get_buckyos_api_runtime().map_err(|e| e.to_string())?;
        runtime
            .renew_token_from_verify_hub()
            .await
            .map_err(|e| e.to_string())?;
        runtime
            .get_msg_center_client()
            .await
            .map_err(|e| e.to_string())
    }
}

#[async_trait]
impl MailService for ZoneMailService {
    async fn list_inboxes(&self, owner: &DID) -> Result<Vec<MailboxAddress>, String> {
        Self::client()
            .await?
            .list_mailboxes(owner.clone(), MailboxKind::Inbox)
            .await
            .map_err(|e| e.to_string())
    }

    async fn next_unread(
        &self,
        mailbox: &MailboxAddress,
    ) -> Result<Option<MailboxRecordWithObject>, String> {
        Self::client()
            .await?
            .get_next(
                mailbox.clone(),
                MailboxKind::Inbox,
                Some(vec![RecipientState::Unread]),
                Some(false),
                Some(true),
            )
            .await
            .map_err(|e| e.to_string())
    }

    async fn mark_read(&self, record_id: &str) -> Result<(), String> {
        Self::client()
            .await?
            .update_record_state(record_id.to_string(), RecipientState::Read)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn recent_read(
        &self,
        mailbox: &MailboxAddress,
        limit: usize,
    ) -> Result<Vec<MailboxRecordWithObject>, String> {
        let page = Self::client()
            .await?
            .list_box_by_time(
                mailbox.clone(),
                MailboxKind::Inbox,
                Some(vec![RecipientState::Read]),
                Some(limit),
                None,
                None,
                Some(true),
                Some(true),
            )
            .await
            .map_err(|e| e.to_string())?;
        let mut items = page.items;
        items.reverse();
        Ok(items)
    }

    async fn post_send(&self, msg: MsgObject, key: &str) -> Result<PostSendResult, String> {
        Self::client()
            .await?
            .post_send(msg, Some(key.to_string()))
            .await
            .map_err(|e| e.to_string())
    }

    async fn memory_mode(&self, owner: &DID, session_id: &str) -> Result<SessionMemoryMode, String> {
        match Self::client()
            .await?
            .get_session_state(owner.clone(), session_id.to_string())
            .await
        {
            Ok(state) => Ok(state.map(|s| s.memory_mode).unwrap_or_default()),
            // The zone's policy keeps the agent out of its owner's sessions.
            Err(kRPC::RPCErrors::NoPermission(e)) => {
                log::warn!("ui: memory mode of {session_id} not readable: {e}");
                Ok(SessionMemoryMode::Normal)
            }
            Err(e) => Err(e.to_string()),
        }
    }

    async fn sender_of(&self, msg_id: &ndn_lib::ObjId) -> Result<Option<DID>, String> {
        Self::client()
            .await?
            .get_message(msg_id.clone())
            .await
            .map(|msg| msg.map(|m| m.from))
            .map_err(|e| e.to_string())
    }

    async fn edit_capability(&self, msg: MsgObject) -> Result<MsgEditCapability, String> {
        Self::client()
            .await?
            .get_edit_capability(msg)
            .await
            .map_err(|e| e.to_string())
    }
}

/// The words the runtime itself says for the agent, from the agent package
/// (`i18n/<language>.toml`): in the language `[runtime] language` names,
/// else in the owner's.
#[derive(Clone)]
pub struct AgentTexts {
    pub agent_root: PathBuf,
    pub language: Option<String>,
    pub notify: Option<Arc<dyn libopendan::notify::NotifyHost>>,
}

impl AgentTexts {
    pub async fn language(&self) -> String {
        match (&self.language, &self.notify) {
            (Some(language), _) => language.clone(),
            (None, Some(notify)) => notify.owner_locale().await.to_string(),
            (None, None) => buckyos_api::DEFAULT_LOCALE.to_string(),
        }
    }

    pub async fn outbound(&self) -> OutboundTexts {
        OutboundTexts::load(&self.agent_root, &self.language().await)
    }
}

/// The package's texts for `language`, nearest first: its own (`zh-TW`),
/// the plain language's (`zh`), English for what these lack.
fn text_tables(agent_root: &std::path::Path, language: &str) -> Vec<toml::Table> {
    let plain = language.split('-').next().unwrap_or_default();
    let mut names = vec![language, plain, buckyos_api::DEFAULT_LOCALE];
    names.dedup();
    names
        .into_iter()
        .filter_map(|name| {
            let text = std::fs::read_to_string(agent_root.join("i18n").join(format!("{name}.toml"))).ok()?;
            toml::from_str(&text).ok()
        })
        .collect()
}

fn text_of<'a>(tables: &'a [toml::Table], table: &str, key: &str) -> Option<&'a str> {
    tables
        .iter()
        .filter_map(|t| t.get(table)?.get(key)?.as_str())
        .find(|text| !text.trim().is_empty())
}

/// Texts of the agent package (`i18n/<language>.toml`, table `[outbound]`).
/// A text the package does not carry is simply not sent.
#[derive(Debug, Clone, Default)]
pub struct OutboundTexts {
    /// Sent by msg-center in place of a reply whose delivery died.
    pub delivery_failure_notice: Option<String>,
    /// Sent when a Turn answering a message failed.
    pub turn_failed: Option<String>,
    /// Sent instead of `turn_failed` when the AI service refused the Turn
    /// under the owner's AI policy, where others read it: no limit or
    /// balance (design/aicc/aicc_user_policy.md §6).
    pub ai_quota_limited: Option<String>,
    /// The same refusal told to the owner in a direct chat: where to look.
    pub ai_quota_limited_owner: Option<String>,
    /// The owner's AI Credit balance is used up (`credit_insufficient`),
    /// told to the owner in a direct chat.
    pub ai_credit_insufficient_owner: Option<String>,
    /// The owner's model is not open to them (`resource_not_permitted`).
    pub ai_resource_not_permitted_owner: Option<String>,
    /// The AI Provider's own account has no balance left
    /// (`provider_balance_exhausted`), told to the owner in a direct chat;
    /// AICC sent the owner a notification with the balance page.
    pub ai_provider_balance_exhausted_owner: Option<String>,
    /// Sent when the reply could not be converted into a message.
    pub convert_failed: Option<String>,
    /// The placeholder of a Turn that takes long. Without it no placeholder
    /// is sent.
    pub accepted: Option<String>,
    /// Ends the placeholder of a stopped Turn.
    pub stopped: Option<String>,
    /// Ends the placeholder of a Turn that finished without a reply.
    pub finished: Option<String>,
    /// A usecase without a model was answered by the fallback LLM
    /// (`{usecase}`, `{model}`).
    pub route_fallback_coverage: Option<String>,
    /// A usecase's model was unavailable and another one answered
    /// (`{usecase}`, `{model}`, `{replaced}`).
    pub route_fallback_unavailable: Option<String>,
    /// Names of the usecases in the notices (table `[usecase]`, key =
    /// usecase with `.` replaced by `_`); an unnamed one shows its id.
    pub usecases: BTreeMap<String, String>,
}

impl OutboundTexts {
    pub fn load(agent_root: &std::path::Path, language: &str) -> Self {
        let tables = text_tables(agent_root, language);
        let get = |k: &str| text_of(&tables, "outbound", k).map(str::to_string);
        Self {
            delivery_failure_notice: get("delivery_failure_notice"),
            turn_failed: get("turn_failed"),
            ai_quota_limited: get("ai_quota_limited"),
            ai_quota_limited_owner: get("ai_quota_limited_owner"),
            ai_credit_insufficient_owner: get("ai_credit_insufficient_owner"),
            ai_resource_not_permitted_owner: get("ai_resource_not_permitted_owner"),
            ai_provider_balance_exhausted_owner: get("ai_provider_balance_exhausted_owner"),
            convert_failed: get("convert_failed"),
            accepted: get("accepted"),
            stopped: get("stopped"),
            finished: get("finished"),
            route_fallback_coverage: get("route_fallback_coverage"),
            route_fallback_unavailable: get("route_fallback_unavailable"),
            usecases: tables
                .iter()
                .rev()
                .filter_map(|t| t.get("usecase")?.as_table())
                .flatten()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                .collect(),
        }
    }

    /// The notice of a fallback note in the agent's language (`None`: the
    /// package has no text for it).
    pub fn route_notice(&self, note: &RouteFallbackNote) -> Option<String> {
        let template = match note.kind {
            RouteFallbackKind::Coverage => self.route_fallback_coverage.as_ref()?,
            RouteFallbackKind::Unavailable => self.route_fallback_unavailable.as_ref()?,
        };
        let usecase = self
            .usecases
            .get(&note.usecase.replace('.', "_"))
            .cloned()
            .unwrap_or_else(|| note.usecase.clone());
        Some(
            template
                .replace("{usecase}", &usecase)
                .replace("{model}", &note.model)
                .replace("{replaced}", note.replaced.as_deref().unwrap_or("")),
        )
    }
}

/// `content.machine.intent` of a fallback notice: the conversation shows it
/// apart from the Agent's own replies.
pub const ROUTE_FALLBACK_INTENT: &str = "opendan.route_fallback";

/// Replies of hosted sessions → `post_send`.
pub struct MsgCenterSink {
    pub mail: Arc<dyn MailService>,
    pub texts: AgentTexts,
}

impl MsgCenterSink {
    fn notice(&self, mut base: MsgObject, text: &Option<String>) -> Option<MsgObject> {
        let text = text.clone()?;
        base.content.content = text;
        // A notice never triggers another notice.
        base.meta
            .insert("delivery_failure_fallback".to_string(), Value::Bool(true));
        Some(base)
    }

    fn text(mut base: MsgObject, text: &Option<String>) -> Option<MsgObject> {
        base.content.content = text.clone()?;
        Some(base)
    }
}

#[async_trait]
impl OutboundSink for MsgCenterSink {
    async fn compose(
        &self,
        _cfg: &SessionConfig,
        base: MsgObject,
        reply: &TurnReply,
        objects: Option<&dyn ObjectStore>,
    ) -> libopendan::Result<Option<MsgObject>> {
        let texts = self.texts.outbound().await;
        match reply.status {
            TurnStatus::Completed => {}
            // A stop is the user's own request; nothing to add, except to
            // end a placeholder.
            TurnStatus::Stopped => {
                return Ok(reply
                    .has_placeholder
                    .then(|| Self::text(base, &texts.stopped))
                    .flatten());
            }
            // Failures of Turns nobody asked for (timers, task events) have
            // nobody to be reported to.
            TurnStatus::Failed | TurnStatus::BudgetExhausted => {
                if let Some((event, title, _)) = reply.error.as_ref().and_then(buckyos_api::turn_interruption) {
                    if base.kind == MsgObjKind::GroupMsg || base.to.iter().any(|to| to.method == "msgtunnel") {
                        return Ok(None);
                    }
                    if !reply.answers_a_message() && !reply.has_placeholder { return Ok(None); }
                    let mut status = base;
                    status.content.content = buckyos_api::notice_text(&self.texts.language().await, title, &[]);
                    status.content.machine = buckyos_api::machine_content("opendan.turn.interrupted",
                        &json!({"event": event, "turn": reply.turn})).ok();
                    return Ok(Some(status));
                }
                let refusal = reply.error.as_ref().and_then(|error| {
                    match error.get("kind").and_then(Value::as_str)? {
                        libopendan::runner::AI_QUOTA_ERROR_KIND => {
                            Some(error.get("refusal").and_then(Value::as_str).unwrap_or_default())
                        }
                        kind @ libopendan::runner::PROVIDER_BALANCE_EXHAUSTED_ERROR_KIND => {
                            Some(kind)
                        }
                        _ => None,
                    }
                });
                // Only the owner's messages reach a session, but a group reads
                // the reply too: it learns only that the Agent is limited.
                let owner_only = base.kind != MsgObjKind::GroupMsg;
                let candidates = match refusal {
                    None => vec![&texts.turn_failed],
                    // Not the owner's AI policy: a group learns only that it failed.
                    Some(libopendan::runner::PROVIDER_BALANCE_EXHAUSTED_ERROR_KIND) => {
                        if owner_only {
                            vec![
                                &texts.ai_provider_balance_exhausted_owner,
                                &texts.turn_failed,
                            ]
                        } else {
                            vec![&texts.turn_failed]
                        }
                    }
                    Some("resource_not_permitted") if owner_only => vec![
                        &texts.ai_resource_not_permitted_owner,
                        &texts.ai_quota_limited,
                        &texts.turn_failed,
                    ],
                    Some("credit_insufficient") if owner_only => vec![
                        &texts.ai_credit_insufficient_owner,
                        &texts.ai_quota_limited_owner,
                        &texts.ai_quota_limited,
                        &texts.turn_failed,
                    ],
                    Some(_) if owner_only => vec![
                        &texts.ai_quota_limited_owner,
                        &texts.ai_quota_limited,
                        &texts.turn_failed,
                    ],
                    Some(_) => vec![&texts.ai_quota_limited, &texts.turn_failed],
                };
                let text = candidates
                    .into_iter()
                    .find(|text| text.is_some())
                    .unwrap_or(&texts.turn_failed);
                return Ok((reply.answers_a_message() || reply.has_placeholder)
                    .then(|| self.notice(base, text))
                    .flatten());
            }
        }
        match compose_reply(base.clone(), reply, objects).await {
            Ok(Some(mut msg)) => {
                if let Some(text) = &texts.delivery_failure_notice {
                    msg.meta
                        .insert("delivery_failure_notice".to_string(), json!(text));
                }
                Ok(Some(msg))
            }
            Ok(None) => Ok(reply
                .has_placeholder
                .then(|| Self::text(base, &texts.finished))
                .flatten()),
            Err(e) => {
                // The reply itself stays in the worklog.
                log::warn!("reply of turn {} could not be converted: {e}", reply.turn);
                Ok(self.notice(base, &texts.convert_failed))
            }
        }
    }

    async fn notice(
        &self,
        _cfg: &SessionConfig,
        mut base: MsgObject,
        note: &RouteFallbackNote,
    ) -> Option<MsgObject> {
        // Which model answers is the owner's business, not a group's.
        if base.kind == MsgObjKind::GroupMsg {
            return None;
        }
        base.content.content = self.texts.outbound().await.route_notice(note)?;
        base.content.machine = buckyos_api::machine_content(ROUTE_FALLBACK_INTENT, note).ok();
        Some(base)
    }

    async fn placeholder(
        &self,
        _cfg: &SessionConfig,
        base: MsgObject,
        _turn: u64,
    ) -> Option<MsgObject> {
        let msg = Self::text(base, &self.texts.outbound().await.accepted)?;
        // Unknown counts as not editable: the Turn then only sends its reply.
        match self.mail.edit_capability(msg.clone()).await {
            Ok(c) if c.editable => Some(msg),
            Ok(c) => {
                log::debug!(
                    "no placeholder for {:?}: {}",
                    msg.to,
                    c.reason.unwrap_or_else(|| "not editable".to_string())
                );
                None
            }
            Err(e) => {
                log::debug!("no placeholder for {:?}: edit capability unknown: {e}", msg.to);
                None
            }
        }
    }

    async fn send(&self, _sid: &str, record: &OutboundRecord) -> SendResult {
        match self.mail.post_send(record.msg.clone(), &record.key).await {
            Ok(r) if r.ok => SendResult::Sent {
                msg_id: Some(r.msg_id.to_string()),
                deliveries: r.deliveries.into_iter().map(|d| d.delivery_id).collect(),
            },
            Ok(r) => SendResult::Rejected {
                reason: r.reason.unwrap_or_else(|| "rejected by msg-center".to_string()),
            },
            Err(error) => SendResult::Retry { error },
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct InboxStatus {
    pub route_key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub delivered: u64,
    pub dropped: u64,
    /// Why the inbox is not being drained right now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held: Option<String>,
    pub last_at_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct UiStatus {
    pub scans: u64,
    pub last_scan_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    pub inboxes: Vec<InboxStatus>,
}

/// The owner's group settings.
#[derive(Debug, Clone, Default)]
struct GroupRules {
    allow: bool,
    settings: GroupChatSettings,
    trigger: MessageConditions,
}

impl GroupRules {
    fn new(allow: bool, settings: GroupChatSettings) -> Self {
        let trigger = MessageConditions::new(settings.triggers.as_deref());
        for (n, why) in &trigger.unknown {
            log::warn!("ui: group condition {n} is never met: {why}");
        }
        Self { allow, settings, trigger }
    }
}

pub struct UiModule {
    pub config: AgentConfig,
    pub agent: Arc<dyn AgentStateClient>,
    pub who: String,
    /// The agent's owner: the only sender whose messages reach a session.
    pub owner: DID,
    /// Last known group settings, read again when a group message comes in.
    group: Mutex<GroupRules>,
    records: Arc<dyn AgentRecords>,
    pub mail: Arc<dyn MailService>,
    /// `None`: voice notes reach the session as recordings only.
    speech: Option<Arc<dyn SpeechService>>,
    /// What was heard in the voice notes not posted yet (message key →
    /// transcript): a record held at a full queue is transcribed once.
    heard: Mutex<BTreeMap<String, Hearing>>,
    pub channels: Arc<dyn InputChannelFactory>,
    pub supervisor: Arc<Supervisor>,
    /// Where session directories are created.
    pub sessions_dir: PathBuf,
    /// The agent's browser: its conversation's sessions get the browser's manual.
    browser: Arc<BrowserModule>,
    texts: AgentTexts,
    status: Mutex<BTreeMap<String, InboxStatus>>,
    scan: Mutex<UiStatus>,
    /// Interruptions the conversation was already told about (session id →
    /// when it was interrupted).
    told: Mutex<BTreeMap<String, u64>>,
}

/// How long `rotate` waits for the archived session to end.
const ARCHIVE_WAIT: Duration = Duration::from_secs(20);

/// How long a voice note waits for its transcript before it is delivered
/// as a recording (the inbox is held meanwhile).
const TRANSCRIBE_WAIT: Duration = Duration::from_secs(60);

/// Built-in words of the chat commands, for a package without `[commands]`
/// in its i18n.
const COMMAND_TEXTS: &[(&str, &str)] = &[
    ("nothing_to_stop", "Nothing is in progress."),
    ("cleaned", "Started a new conversation. The earlier one is kept and can still be looked up."),
    ("already_new", "This is already a new conversation."),
    ("clean_refused", "Background work started in this conversation is still running: {works}. Stop it or wait for it, then start a new conversation."),
    ("clean_pending", "The earlier conversation is being closed; your next message starts a new one."),
    ("resumed", "Resumed {count} interrupted session(s)."),
    ("nothing_to_resume", "Nothing was interrupted."),
    ("interrupted_notice", "I restarted while working on your last message, so it is on hold. Send /resume to go on with it, or /stop to drop it; this message waits until then."),
    ("command_failed", "That did not work: {error}"),
];

/// Reservation key of generation `generation` of the inbox `route_key`. The
/// address itself has `:`, `/` and `%`; a session id goes into kevent paths.
pub fn ui_session_key(agent_did: &str, route_key: &str, generation: usize) -> String {
    format!(
        "ui-{}",
        libopendan::ids::h(&["ui", agent_did, route_key, &generation.to_string()])
    )
}

impl UiModule {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        config: AgentConfig,
        agent: Arc<dyn AgentStateClient>,
        who: &str,
        owner: DID,
        settings: &AgentSettings,
        records: Arc<dyn AgentRecords>,
        mail: Arc<dyn MailService>,
        speech: Option<Arc<dyn SpeechService>>,
        channels: Arc<dyn InputChannelFactory>,
        supervisor: Arc<Supervisor>,
        sessions_dir: PathBuf,
        browser: Arc<BrowserModule>,
        texts: AgentTexts,
    ) -> Arc<Self> {
        Arc::new(Self {
            config,
            agent,
            who: who.to_string(),
            owner,
            group: Mutex::new(GroupRules::new(settings.allow_group, settings.group_chat.clone())),
            records,
            mail,
            speech,
            heard: Mutex::new(BTreeMap::new()),
            channels,
            supervisor,
            sessions_dir,
            browser,
            texts,
            status: Mutex::new(BTreeMap::new()),
            scan: Mutex::new(UiStatus::default()),
            told: Mutex::new(BTreeMap::new()),
        })
    }

    pub fn status(&self) -> UiStatus {
        let mut s = self.scan.lock().expect("scan").clone();
        s.inboxes = self.status.lock().expect("status").values().cloned().collect();
        s
    }

    fn note(&self, route_key: &str, f: impl FnOnce(&mut InboxStatus)) {
        let mut all = self.status.lock().expect("status");
        let s = all.entry(route_key.to_string()).or_insert_with(|| InboxStatus {
            route_key: route_key.to_string(),
            ..Default::default()
        });
        f(s);
        s.last_at_ms = libopendan::now_ms();
    }

    /// A word of a chat command in the agent's language (`i18n/<lang>.toml
    /// [commands]`, else built in), `{name}` replaced.
    async fn command_text(&self, key: &str, vars: &[(&str, &str)]) -> String {
        let tables = text_tables(&self.texts.agent_root, &self.texts.language().await);
        let text = text_of(&tables, "commands", key)
            .or_else(|| COMMAND_TEXTS.iter().find(|(k, _)| *k == key).map(|(_, t)| *t))
            .unwrap_or_default();
        buckyos_api::fill_text(text, vars)
    }

    /// Say `text` in the conversation `msg` came from (no session involved).
    async fn say(&self, msg: &MsgObject, key: &str, what: &str, text: String) {
        let route = ReplyRoute::of_msg(
            key,
            &SessionMsg {
                msg: msg.clone(),
                delivery: MsgDelivery::default(),
            },
        );
        let base = match outbound_base(&route, self.agent.agent_did()) {
            Ok(Some(base)) => base,
            _ => return,
        };
        let mut out = base;
        out.content.content = text;
        if let Err(e) = self.mail.post_send(out, &format!("{what}:{key}")).await {
            log::warn!("ui: {what} not sent: {e}");
        }
    }

    /// The UI sessions bound to `route_key`, every generation.
    async fn generations(&self, route_key: &str) -> libopendan::Result<Vec<RegistryEntry>> {
        Ok(self
            .agent
            .sessions()
            .query(&RegistryQuery {
                kind: Some(SessionKind::Ui),
                ..Default::default()
            })
            .await?
            .into_iter()
            .filter(|e| e.route_key.as_deref() == Some(route_key))
            .collect())
    }

    fn latest_open(bound: &[RegistryEntry]) -> Option<&RegistryEntry> {
        bound
            .iter()
            .filter(|e| e.status.run_state != RunState::Finished)
            .max_by_key(|e| e.status.updated_at_ms)
    }

    pub(crate) async fn message_status(
        &self,
        peer: String,
        session: String,
        msg_id: ndn_lib::ObjId,
    ) -> libopendan::Result<Value> {
        if peer != self.owner.to_string() {
            return Err(OpenDanError::Forbidden("only the owner's messages can be queried".into()));
        }
        if msg_id.obj_type != ndn_lib::OBJ_TYPE_MSG || msg_id.obj_hash.is_empty() {
            return Err(OpenDanError::InvalidArgument("msg_id must be a message ObjId".into()));
        }
        let route = MailboxAddress::new(parse_did(self.agent.agent_did())?, Some(session.clone()))
            .map_err(OpenDanError::InvalidArgument)?;
        let mut bound = self.generations(&route.to_string()).await?;
        bound.sort_by_key(|e| std::cmp::Reverse(e.status.updated_at_ms));
        let key = msg_id.to_string();
        let found = tokio::task::spawn_blocking(move || -> libopendan::Result<_> {
            for entry in bound {
                let sd = libopendan::SessionDir::open(&entry.location)?;
                let cfg = sd.config()?;
                if !cfg.channels.outbound.as_ref().is_some_and(|out| {
                    out.to == peer && out.kind == "chat" && out.to_session.as_ref() == Some(&session)
                }) {
                    continue;
                }
                let state = sd.state()?;
                if let Some(status) = message_progress(&state, &sd.worklog(), &key)? {
                    let waiting = status == MessageProgress::Running && state.run_state == RunState::Waiting
                        && !state.watched_tasks.is_empty();
                    let probe = state.open_turn.filter(|_| waiting)
                        .map(|turn| (entry.session_id, turn, state.watched_tasks));
                    return Ok(Some((status, probe)));
                }
            }
            Ok(None)
        })
        .await
        .map_err(|e| OpenDanError::Other(format!("read message status: {e}")))??;
        let Some((status, probe)) = found else { return Ok(json!({"status": "pending"})) };
        if let (Some((sid, turn, tasks)), Some(notify)) = (probe, self.agent.notifies()) {
            if awaiting_answer(notify, self.agent.agent_did(), &sid, &turn, &tasks).await? {
                return Ok(json!(MessageProgress::WaitingUser));
            }
        }
        Ok(json!(status))
    }

    /// The session of the conversation right now, if it has one.
    async fn current(&self, route_key: &str) -> libopendan::Result<Option<RegistryEntry>> {
        Ok(Self::latest_open(&self.generations(route_key).await?).cloned())
    }

    /// Unfinished work sessions below `sid` (every level).
    async fn unfinished_works(&self, sid: &str) -> libopendan::Result<Vec<RegistryEntry>> {
        let mut out: Vec<RegistryEntry> = Vec::new();
        let mut at = vec![sid.to_string()];
        while !at.is_empty() {
            let below = self.agent.sessions().children_of(&at).await?;
            at = below.iter().map(|e| e.session_id.clone()).collect();
            out.extend(below.into_iter().filter(|e| e.status.run_state != RunState::Finished));
        }
        Ok(out)
    }

    /// Archive the UI session `sid` (clean): it ends as stopped, kept as it
    /// is; the next message of its conversation opens a new generation.
    /// Refused while work it started is unfinished. Returns once the
    /// registry shows it finished (`finished: false`: still ending).
    pub async fn rotate(&self, sid: &str, who: &str) -> libopendan::Result<Value> {
        let entry = self
            .agent
            .sessions()
            .lookup(sid)
            .await?
            .ok_or_else(|| OpenDanError::NotFound(format!("session {sid}")))?;
        if entry.kind != SessionKind::Ui {
            return Err(OpenDanError::InvalidArgument(format!("session {sid} is not a UI session")));
        }
        if entry.driver.principal != self.who {
            return Err(OpenDanError::NotDriver {
                session_id: sid.to_string(),
                principal: self.who.clone(),
                driver: entry.driver.principal,
            });
        }
        if entry.status.run_state == RunState::Finished {
            return Ok(json!({ "archived": sid, "finished": true }));
        }
        let works = self.unfinished_works(sid).await?;
        if !works.is_empty() {
            return Err(OpenDanError::InvalidArgument(format!(
                "unfinished_works: {} work session(s) this conversation started are not finished ({}); stop them or wait, then start a new conversation",
                works.len(),
                works.iter().map(|e| e.session_id.as_str()).collect::<Vec<_>>().join(", ")
            )));
        }
        let input = PostedInput::control(
            who,
            format!("archive:{}", libopendan::ids::new_runner_id()),
            ControlCommand::Stop {
                reason: Some(format!("archived by {who}: a new conversation starts")),
                scope: StopScope::Archive,
            },
        );
        self.agent.sessions().post_input(sid, &input).await?;
        self.supervisor.ensure_task(sid, "archive").await?;
        let started = std::time::Instant::now();
        while started.elapsed() < ARCHIVE_WAIT {
            let finished = self
                .agent
                .sessions()
                .lookup(sid)
                .await?
                .is_none_or(|e| e.status.run_state == RunState::Finished);
            if finished {
                log::info!("ui: session {sid} archived by {who}");
                return Ok(json!({ "archived": sid, "finished": true }));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok(json!({ "archived": sid, "finished": false }))
    }

    /// The conversation `to_session` became the browser conversation: a UI
    /// session it has without the browser's manual is archived, so that its
    /// next message opens one with it. Not while it is in a Turn or has
    /// unfinished work: it gets the manual with its next session then.
    pub async fn browser_bound(self: &Arc<Self>, to_session: &str) {
        let owner = self.owner.to_string();
        let Some(entry) = crate::browser::sessions::ui_session_of(self.agent.as_ref(), Some(&owner), to_session).await else { return };
        let Ok(sd) = libopendan::SessionDir::open(&entry.location) else { return };
        let has = sd.config().is_ok_and(|cfg| cfg.prompt.cmd_skills.iter().any(|n| n == crate::browser::sessions::CMD_SKILL));
        if has || sd.state().map_or(true, |st| st.open_turn.is_some()) {
            return;
        }
        let ui = self.clone();
        tokio::spawn(async move {
            match ui.rotate(&entry.session_id, &owner).await {
                Ok(_) => log::info!("ui: session {} archived: its conversation became the browser conversation", entry.session_id),
                Err(e) => log::info!("ui: session {} of the browser conversation kept: {e}", entry.session_id),
            }
        });
    }

    /// Resume what a restart interrupted in the conversation of `sid`: the
    /// session itself (its interrupted sub sessions follow), else the
    /// topmost interrupted sessions below it. Returns how many were told.
    pub async fn resume_interrupted(&self, sid: &str, who: &str) -> libopendan::Result<usize> {
        let mut told = 0;
        let mut at = vec![self
            .agent
            .sessions()
            .lookup(sid)
            .await?
            .ok_or_else(|| OpenDanError::NotFound(format!("session {sid}")))?];
        while let Some(e) = at.pop() {
            if e.status.run_state == RunState::Finished {
                continue;
            }
            if e.status.paused == Some(PauseSource::Interrupted) {
                let input = PostedInput::control(
                    who,
                    format!("resume:{}", libopendan::ids::new_runner_id()),
                    ControlCommand::Resume { reason: Some("resumed after the restart".into()) },
                );
                self.agent.sessions().post_input(&e.session_id, &input).await?;
                let _ = self.supervisor.ensure_task(&e.session_id, "resume").await;
                told += 1;
                continue;
            }
            at.extend(self.agent.sessions().children_of(&[e.session_id.clone()]).await?);
        }
        Ok(told)
    }

    /// A chat command the host handles itself. `Ok(false)`: hold the inbox.
    async fn command(&self, route_key: &str, msg: &MsgObject, key: &str, name: &str) -> Result<bool, String> {
        let current = self.current(route_key).await.map_err(|e| e.to_string())?;
        let who = self.owner.to_string();
        let text = match (name, current) {
            ("clean" | "new", None) => self.command_text("already_new", &[]).await,
            ("clean" | "new", Some(e)) => match self.rotate(&e.session_id, &who).await {
                Ok(r) if r["finished"] == true => self.command_text("cleaned", &[]).await,
                Ok(_) => self.command_text("clean_pending", &[]).await,
                Err(OpenDanError::InvalidArgument(m)) if m.starts_with("unfinished_works") => {
                    let works = self.unfinished_works(&e.session_id).await.map_err(|e| e.to_string())?;
                    let names = works
                        .iter()
                        .map(|w| w.title.clone().unwrap_or_else(|| w.session_id.clone()))
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.command_text("clean_refused", &[("works", &names)]).await
                }
                Err(e) => self.command_text("command_failed", &[("error", &e.to_string())]).await,
            },
            ("resume", None) => self.command_text("nothing_to_resume", &[]).await,
            ("resume", Some(e)) => match self.resume_interrupted(&e.session_id, &who).await {
                Ok(0) => self.command_text("nothing_to_resume", &[]).await,
                Ok(n) => self.command_text("resumed", &[("count", &n.to_string())]).await,
                Err(e) => self.command_text("command_failed", &[("error", &e.to_string())]).await,
            },
            _ => return Ok(true),
        };
        self.say(msg, key, "cmd", text).await;
        Ok(true)
    }

    /// A message reached a conversation whose Turn a restart interrupted:
    /// it waits in the queue, and the user is told once how to go on.
    async fn tell_interrupted(&self, sid: &str, msg: &MsgObject, key: &str) {
        let Ok(Some(entry)) = self.agent.sessions().lookup(sid).await else {
            return;
        };
        if entry.status.paused != Some(PauseSource::Interrupted) {
            return;
        }
        let at = libopendan::SessionDir::open(&entry.location)
            .and_then(|d| d.state())
            .ok()
            .and_then(|st| st.paused)
            .map(|p| p.at_ms)
            .unwrap_or_default();
        if self.told.lock().expect("told").insert(sid.to_string(), at) == Some(at) {
            return;
        }
        self.say(msg, key, "interrupted", self.command_text("interrupted_notice", &[]).await).await;
    }

    /// The session bound to `route_key`: the latest unfinished one, else a
    /// new generation created from the rule's template. `None`: the inbox is
    /// driven by someone else, its session is ending (the record waits for
    /// the next generation), or no rule takes this kind of message.
    async fn session_for(
        &self,
        route_key: &str,
        first: &MsgObject,
        key: &str,
        binding: Option<OutboundBinding>,
    ) -> libopendan::Result<Option<String>> {
        let bound = self.generations(route_key).await?;
        if let Some(current) = Self::latest_open(&bound) {
            if current.driver.principal != self.who {
                self.note(route_key, |s| {
                    s.held = Some(format!("driven by {}", current.driver.principal))
                });
                return Ok(None);
            }
            // The registry follows the session's own state: one that is
            // ending takes nothing more.
            let ending = libopendan::SessionDir::open(&current.location)
                .and_then(|d| d.state())
                .is_ok_and(|st| st.is_finished() || st.stop_requested);
            if ending {
                self.note(route_key, |s| s.held = Some(format!("session {} is ending", current.session_id)));
                let _ = self.supervisor.ensure_task(&current.session_id, "ending").await;
                return Ok(None);
            }
            return Ok(Some(current.session_id.clone()));
        }
        let on = if first.kind == MsgObjKind::GroupMsg {
            ON_MSG_GROUP
        } else {
            ON_MSG_CHAT
        };
        let Some(rule) = self.config.ui_rule(on) else {
            self.note(route_key, |s| s.held = Some(format!("no [[loader.ui]] rule for {on}")));
            return Ok(None);
        };
        let template = SessionTemplate::load(&rule.session_class, self.agent.agent_root())?;
        // The objective is the conversation's design intent; whose
        // conversation it is stays in the route key.
        let mut spec = template.spec(template.objective_or_default(on == ON_MSG_GROUP));
        spec.session_id = Some(
            self.agent
                .sessions()
                .reserve_id(
                    SessionKind::Ui,
                    &ui_session_key(self.agent.agent_did(), route_key, bound.len()),
                    Some(&self.sessions_dir),
                )
                .await?,
        );
        spec.route_key = Some(route_key.to_string());
        spec.owner = Some(self.owner.to_string());
        spec.driver = Some(self.who.clone());
        spec.via = "opendan".to_string();
        spec.prompt.llm_context = self.config.llm_context.clone();
        spec.freeze = true;
        // The conversation an inbox stands for does not change: where the
        // replies go is fixed here and checked against every reply. A
        // notification shown first brings its conversation's coordinates.
        spec.outbound = match binding {
            Some(b) => Some(b),
            None => {
                let ReplyRoute::Message {
                    to,
                    to_session,
                    kind,
                    ..
                } = ReplyRoute::of_msg(
                    key,
                    &SessionMsg {
                        msg: first.clone(),
                        delivery: MsgDelivery::default(),
                    },
                )
                else {
                    return Ok(None);
                };
                Some(OutboundBinding {
                    to,
                    to_session,
                    kind,
                })
            }
        };
        let to_session = spec.outbound.as_ref().and_then(|o| o.to_session.clone());
        // A native chat with the owner: how the owner created it.
        if on == ON_MSG_CHAT && spec.outbound.as_ref().is_some_and(|o| o.to == self.owner.to_string()) {
            let own = to_session
                .clone()
                .unwrap_or_else(|| format!("dm:{}", self.agent.agent_did()));
            spec.policy.memory = self
                .mail
                .memory_mode(&self.owner, &own)
                .await
                .map_err(OpenDanError::Other)?
                .into();
        }
        if to_session.is_some() && to_session == self.browser.default_session() {
            libopendan::template::add_own_cmd_skills(&mut spec, &[crate::browser::sessions::CMD_SKILL]);
            libopendan::template::set_serial_work(&mut spec);
        }
        let sd = create_session(
            &self.sessions_dir,
            spec,
            self.agent.as_ref(),
            &self.who,
            self.channels.as_ref(),
        )
        .await?;
        log::info!("ui: inbox {route_key} bound to new session {}", sd.sid());
        Ok(Some(sd.sid().to_string()))
    }

    fn bridge_ctx(&self) -> MsgBridgeCtx {
        MsgBridgeCtx {
            agent_did: parse_did(self.agent.agent_did()).ok(),
            owner: self.owner.clone(),
            allow_group: false,
            group: None,
            commands: [
                ("stop", SlashCommand::Stop),
                ("cancel", SlashCommand::Stop),
                ("clean", SlashCommand::App),
                ("new", SlashCommand::App),
                ("resume", SlashCommand::App),
            ]
            .into_iter()
            .map(|(name, command)| (name.to_string(), command))
            .collect(),
            contact_name: None,
            conversation_name: None,
        }
    }

    /// The owner may change the group settings while the agent runs.
    async fn group_rules(&self) -> GroupRules {
        match records::settings(self.records.as_ref()).await {
            Ok(s) => {
                let mut rules = self.group.lock().expect("group rules");
                if rules.allow != s.allow_group || rules.settings != s.group_chat {
                    *rules = GroupRules::new(s.allow_group, s.group_chat);
                }
                rules.clone()
            }
            Err(e) => {
                log::warn!("ui: agent settings not readable ({e}); group chat stays as it was");
                self.group.lock().expect("group rules").clone()
            }
        }
    }

    /// Whether the group message starts a turn: checked before any
    /// inference, looking up only what the conditions need.
    async fn group_verdict(
        &self,
        mailbox: &MailboxAddress,
        msg: &MsgObject,
        sender: &DID,
        rules: &GroupRules,
        ctx: &MsgBridgeCtx,
    ) -> TriggerVerdict {
        let trigger: &dyn GroupTrigger = &rules.trigger;
        let needs = trigger.needs();
        let mut input = TriggerInput::new(msg, sender, &self.owner, ctx.agent_did.as_ref());
        if needs.reply {
            if let (Some(target), Some(agent)) = (&msg.thread.reply_to, &ctx.agent_did) {
                input.replies_to_agent = match self.mail.sender_of(target).await {
                    Ok(from) => from.as_ref() == Some(agent),
                    Err(e) => {
                        log::warn!("ui: message {} not readable: {e}", target.to_string());
                        false
                    }
                };
            }
        }
        if needs.recent {
            match self.mail.recent_read(mailbox, rules.settings.context_messages()).await {
                Ok(read) => {
                    input.recent = read
                        .into_iter()
                        .filter_map(|r| {
                            let msg = r.msg?;
                            Some(RecentMessage {
                                from: msg.from.to_string(),
                                name: r.record.from_name,
                                text: msg.content.content,
                                at_ms: msg.created_at_ms,
                            })
                        })
                        .collect()
                }
                Err(e) => log::warn!("ui: latest messages of {} not readable: {e}", mailbox.to_string()),
            }
        }
        if needs.budget {
            let defaults = SessionTemplate::load("goal", self.agent.agent_root())
                .ok()
                .and_then(|t| t.goal)
                .unwrap_or_default();
            input.budget = libopendan::goal::agent_usage(self.agent.as_ref(), &defaults, input.now_ms)
                .await
                .ok()
                .and_then(|u| serde_json::to_value(u).ok())
                .unwrap_or_default();
        }
        trigger.check(&input).await
    }

    /// What speech recognition hears in the voice note `msg`, asked once per
    /// message. No transcript: no voice note, no words, or none in time — the
    /// session gets the recording alone and can listen itself, unless the
    /// Zone has no speech recognition model, which the session is told.
    async fn hearing(&self, msg: &MsgObject, key: &str) -> Hearing {
        let Some(speech) = self.speech.as_ref() else {
            return Hearing::default();
        };
        if !msg.content.content.trim().is_empty() {
            return Hearing::default();
        }
        let Some((recording, _)) = voice_note(msg) else {
            return Hearing::default();
        };
        if let Some(known) = self.heard.lock().expect("heard").get(key) {
            return known.clone();
        }
        let heard = match tokio::time::timeout(TRANSCRIBE_WAIT, speech.transcribe(recording, key)).await {
            Ok(Ok(text)) => Hearing {
                transcript: text
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty() && t.len() <= MAX_TRANSCRIPT_BYTES),
                untranscribed: None,
            },
            Ok(Err(e)) => {
                log::warn!("ui: voice note {key} was not transcribed: {e}");
                Hearing {
                    transcript: None,
                    untranscribed: matches!(e, SpeechError::NoModel(_)).then_some(Untranscribed::NoSpeechModel),
                }
            }
            Err(_) => {
                log::warn!("ui: voice note {key} was not transcribed in {TRANSCRIBE_WAIT:?}");
                Hearing::default()
            }
        };
        let mut known = self.heard.lock().expect("heard");
        if known.len() >= 64 {
            known.clear();
        }
        known.insert(key.to_string(), heard.clone());
        heard
    }

    /// Post one record to a session. `false`: the session cannot take it
    /// now (back-pressure, or its queue is being recreated by its driver);
    /// the inbox is held, nothing is acknowledged upstream.
    async fn post(&self, route_key: &str, sid: &str, input: &PostedInput) -> Result<bool, String> {
        match self.agent.sessions().post_input(sid, input).await {
            Ok(_) => Ok(true),
            Err(e @ OpenDanError::InputFull { .. }) => {
                self.note(route_key, |s| s.held = Some(e.to_string()));
                let _ = self.supervisor.ensure_task(sid, "input queue full").await;
                Ok(false)
            }
            Err(e @ OpenDanError::QueueMissing { .. }) => {
                self.note(route_key, |s| s.held = Some(e.to_string()));
                let _ = self.supervisor.ensure_task(sid, "input queue missing").await;
                Ok(false)
            }
            Err(e) => Err(format!("post to {sid}: {e}")),
        }
    }

    /// The group's latest read messages, oldest first, as context of the
    /// request `request_key` (re-posts are deduplicated by the session).
    async fn post_group_context(
        &self,
        mailbox: &MailboxAddress,
        route_key: &str,
        sid: &str,
        request_key: &str,
        context: usize,
        ctx: &MsgBridgeCtx,
    ) -> Result<bool, String> {
        if context == 0 {
            return Ok(true);
        }
        let mut seen: BTreeSet<String> = [request_key.to_string()].into_iter().collect();
        for MailboxRecordWithObject { record, msg } in self.mail.recent_read(mailbox, context).await? {
            let Some(msg) = msg else {
                continue;
            };
            if !seen.insert(msg_key(&msg)) {
                continue;
            }
            let Some(delivery) = context_msg_record(&record, &msg, ctx) else {
                continue;
            };
            let input = match PostedInput::msg(&self.who, msg, delivery) {
                Ok(i) => i,
                Err(e) => {
                    log::debug!("ui: record {} of {route_key} is no context: {e}", record.record_id);
                    continue;
                }
            };
            if !self.post(route_key, sid, &input).await? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Move the unread records of one inbox into its session, oldest first.
    /// A record is acknowledged only after it was posted (or dropped for
    /// good); a full session queue holds the inbox at that record.
    async fn drain(&self, mailbox: &MailboxAddress) -> Result<(), String> {
        let route_key = mailbox.to_string();
        let mut ctx = self.bridge_ctx();
        let mut rules: Option<GroupRules> = None;
        let mut last: Option<String> = None;
        loop {
            let Some(MailboxRecordWithObject { record, msg }) = self.mail.next_unread(mailbox).await?
            else {
                return Ok(());
            };
            if last.as_deref() == Some(record.record_id.as_str()) {
                return Err(format!("record {} stays unread after it was acknowledged", record.record_id));
            }
            let Some(msg) = msg else {
                log::warn!("ui: record {} of {route_key} has no message object; skipped", record.record_id);
                self.mail.mark_read(&record.record_id).await?;
                self.note(&route_key, |s| s.dropped += 1);
                last = Some(record.record_id);
                continue;
            };
            if msg.kind == MsgObjKind::GroupMsg {
                let rules = match &mut rules {
                    Some(r) => r,
                    none => none.insert(self.group_rules().await),
                };
                ctx.allow_group = rules.allow;
                ctx.group = match rules.allow {
                    true => Some(
                        self.group_verdict(mailbox, &msg, &record_sender(&record), rules, &ctx)
                            .await,
                    ),
                    false => None,
                };
            }
            let key = msg_key(&msg);
            let mut output = route_msg_record(&record, &msg, &ctx);
            if let MsgBridgeOutput::Deliver { delivery } = &mut output {
                let hearing = self.hearing(&msg, &key).await;
                delivery.transcript = hearing.transcript;
                delivery.untranscribed = hearing.untranscribed;
            }
            let posted = match &output {
                MsgBridgeOutput::Drop { reason } => {
                    log::debug!("ui: record {} of {route_key} dropped: {reason}", record.record_id);
                    None
                }
                MsgBridgeOutput::AppCommand { name, .. } => {
                    if !self.command(&route_key, &msg, &key, name).await? {
                        return Ok(());
                    }
                    None
                }
                // A control is for the conversation's session as it is: it
                // never opens one.
                MsgBridgeOutput::Control { command, .. } => {
                    let current = self.current(&route_key).await.map_err(|e| e.to_string())?;
                    let stop = matches!(command, ControlCommand::Stop { .. });
                    match current.filter(|e| !stop || e.status.turn_open) {
                        Some(e) => {
                            let input = output
                                .clone()
                                .into_input(&self.who, &msg)
                                .map_err(|e| e.to_string())?
                                .expect("a control produces a record");
                            if !self.post(&route_key, &e.session_id, &input).await? {
                                return Ok(());
                            }
                            Some(e.session_id)
                        }
                        None => {
                            if stop {
                                self.say(&msg, &key, "cmd", self.command_text("nothing_to_stop", &[]).await).await;
                            }
                            None
                        }
                    }
                }
                MsgBridgeOutput::Deliver { .. } | MsgBridgeOutput::Observe { .. } => {
                    let binding = match &output {
                        MsgBridgeOutput::Observe { binding, .. } => Some(binding.clone()),
                        _ => None,
                    };
                    let Some(sid) = self
                        .session_for(&route_key, &msg, &key, binding)
                        .await
                        .map_err(|e| e.to_string())?
                    else {
                        return Ok(());
                    };
                    if msg.kind == MsgObjKind::GroupMsg
                        && matches!(output, MsgBridgeOutput::Deliver { .. })
                        && !self
                            .post_group_context(
                                mailbox,
                                &route_key,
                                &sid,
                                &key,
                                rules.as_ref().map_or(0, |r| r.settings.context_messages()),
                                &ctx,
                            )
                            .await?
                    {
                        return Ok(());
                    }
                    let input = output
                        .clone()
                        .into_input(&self.who, &msg)
                        .map_err(|e| e.to_string())?
                        .expect("deliver / observe produce a record");
                    if !self.post(&route_key, &sid, &input).await? {
                        return Ok(());
                    }
                    if matches!(output, MsgBridgeOutput::Deliver { .. }) {
                        self.tell_interrupted(&sid, &msg, &key).await;
                    }
                    Some(sid)
                }
            };
            self.mail.mark_read(&record.record_id).await?;
            self.heard.lock().expect("heard").remove(&key);
            match posted {
                Some(sid) => {
                    self.note(&route_key, |s| {
                        s.delivered += 1;
                        s.held = None;
                        s.session_id = Some(sid.clone());
                    });
                    if let Err(e) = self.supervisor.ensure_task(&sid, "message").await {
                        log::warn!("ui: session {sid} not hosted: {e}");
                    }
                }
                None => self.note(&route_key, |s| s.dropped += 1),
            }
            last = Some(record.record_id);
        }
    }

    /// One pass over every inbox of the agent.
    pub async fn scan(&self) -> Result<(), String> {
        let owner = parse_did(self.agent.agent_did()).map_err(|e| e.to_string())?;
        let inboxes = self.mail.list_inboxes(&owner).await?;
        let mut first_error = None;
        for mailbox in inboxes {
            if let Err(e) = self.drain(&mailbox).await {
                let route_key = mailbox.to_string();
                log::warn!("ui: inbox {route_key}: {e}");
                self.note(&route_key, |s| s.held = Some(e.clone()));
                first_error.get_or_insert(e);
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    /// Scan, then wait for an inbox event or the polling interval (events
    /// only speed things up), forever.
    pub async fn run(self: Arc<Self>, waker: Arc<dyn Waker>, poll: Duration) {
        let pattern = parse_did(self.agent.agent_did())
            .ok()
            .and_then(|d| buckyos_api::MailboxAddress::new(d, None).ok())
            .map(|mailbox| mailbox.owner_event_pattern());
        let mut backoff = Duration::from_secs(1);
        loop {
            let result = self.scan().await;
            {
                let mut s = self.scan.lock().expect("scan");
                s.scans += 1;
                s.last_scan_ms = libopendan::now_ms();
                s.last_error = result.clone().err();
            }
            match result {
                Ok(()) => {
                    backoff = Duration::from_secs(1);
                    waker.wait(pattern.as_deref(), poll).await;
                }
                Err(_) => {
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                }
            }
        }
    }
}

#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum MessageProgress {
    Running,
    WaitingUser,
    Completed,
    Failed { reason: &'static str },
}

async fn awaiting_answer(
    notify: &dyn libopendan::notify::NotifyHost,
    agent_did: &str,
    sid: &str,
    turn: &OpenTurn,
    tasks: &[String],
) -> libopendan::Result<bool> {
    let questions = notify.list(buckyos_api::NotifyListReq {
        status: Some(vec![buckyos_api::NotifyStatus::Open]),
        kind: Some(buckyos_api::NotifyKind::Input),
        agent_did: Some(agent_did.to_string()),
        session_id: Some(sid.to_string()),
        since_ms: Some(turn.at_ms),
        ..Default::default()
    }).await?;
    Ok(questions.iter().any(|q| {
        q.source.turn.is_none_or(|t| t == turn.index)
            && q.task_id.as_ref().is_some_and(|id| tasks.contains(id))
    }))
}

fn message_progress(
    state: &SessionState,
    worklog: &libopendan::session::Worklog,
    key: &str,
) -> libopendan::Result<Option<MessageProgress>> {
    use MessageProgress::*;
    if state.open_turn.as_ref().is_some_and(|t| t.msg_keys.iter().any(|k| k == key)) {
        let waiting = state.needs_input(false)
            || state.paused.as_ref().is_some_and(|p| matches!(p.source, PauseSource::User | PauseSource::Interrupted));
        return Ok(Some(if waiting { WaitingUser } else { Running }));
    }
    let is_message = |i: &InputRef| i.kind == INPUT_TYPE_MSG && i.key == key;
    let mut reader = worklog.reverse(state.worklog.committed_bytes, 0)?;
    let mut ended = None;
    while let Some((_, entry)) = reader.next_json::<WorklogEntry>()? {
        match entry.body {
            WorklogBody::InputRejected { input, .. } if is_message(&input) => {
                return Ok(Some(Failed { reason: "input_rejected" }));
            }
            WorklogBody::TurnEnded { turn, status, .. } => ended = Some((turn, status)),
            WorklogBody::TurnStarted { turn, inputs, .. } | WorklogBody::InputBatch { turn, inputs, .. }
                if inputs.iter().any(is_message) =>
            {
                let Some((_, status)) = ended.filter(|(index, _)| *index == turn) else {
                    return Ok(None);
                };
                return Ok(Some(match status {
                    TurnStatus::Completed => Completed,
                    TurnStatus::Failed => Failed { reason: "turn_failed" },
                    TurnStatus::BudgetExhausted => Failed { reason: "budget_exhausted" },
                    TurnStatus::Stopped => Failed { reason: "stopped" },
                }));
            }
            _ => {}
        }
    }
    Ok(None)
}

/// `ui.conversation {peer_did, session_id?}`: the UI sessions of one
/// conversation — the one it is in now and every generation before it.
/// A session belongs to the conversation when its replies go to `peer_did`
/// in the chat session `session_id` (a `dm:` id also matches replies bound
/// to no chat session).
pub async fn conversation(agent: &dyn AgentStateClient, peer_did: &str, session_id: Option<&str>) -> libopendan::Result<Value> {
    let mut generations = Vec::new();
    for e in agent
        .sessions()
        .query(&RegistryQuery {
            kind: Some(SessionKind::Ui),
            ..Default::default()
        })
        .await?
    {
        let Ok(sd) = libopendan::SessionDir::open(&e.location) else {
            continue;
        };
        let (Ok(cfg), Ok(state)) = (sd.config(), sd.state()) else {
            continue;
        };
        let bound = cfg.channels.outbound.as_ref().is_some_and(|o| {
            o.to == peer_did
                && match (session_id, o.to_session.as_deref()) {
                    (None, _) => true,
                    (Some(want), Some(have)) => want == have,
                    (Some(want), None) => want.starts_with("dm:"),
                }
        });
        if bound {
            generations.push((e, cfg, state));
        }
    }
    generations.sort_by_key(|(_, cfg, _)| cfg.session.created_at_ms);
    let current = match generations.iter().rev().find(|(e, _, _)| e.status.run_state != RunState::Finished) {
        None => Value::Null,
        Some((e, cfg, state)) => {
            let mut works = 0;
            let mut at = vec![e.session_id.clone()];
            while !at.is_empty() {
                let below = agent.sessions().children_of(&at).await?;
                works += below.iter().filter(|c| c.status.run_state != RunState::Finished).count();
                at = below.into_iter().map(|c| c.session_id).collect();
            }
            let prompt = match &cfg.prompt.frozen {
                None => json!({ "frozen_at_ms": null, "current": true, "changed": [] }),
                Some(frozen) => {
                    let changed = match libopendan::state::refrozen(cfg, agent.behaviors(), agent.agent_root(), "ui.conversation").await {
                        Ok(next) => next
                            .prompt
                            .frozen
                            .as_ref()
                            .map(|new| libopendan::state::frozen_changes(frozen, new))
                            .unwrap_or_default(),
                        Err(err) => {
                            log::warn!("ui: prompt of {} not compared: {err}", e.session_id);
                            Vec::new()
                        }
                    };
                    json!({ "frozen_at_ms": frozen.frozen_at_ms, "current": changed.is_empty(), "changed": changed })
                }
            };
            json!({
                "session_id": e.session_id,
                "route_key": e.route_key,
                "run_state": e.status.run_state,
                "paused": state.paused.as_ref().map(|p| p.source),
                "needs_input": e.status.needs_input,
                "one_line_status": state.one_line_status,
                "open_turn": state.open_turn.as_ref().map(|t| json!({
                    "turn": t.index,
                    "task_id": state.open_turn_task().map(|b| b.task_id.clone()),
                })),
                "unfinished_works": works,
                "prompt": prompt,
                "route_group": cfg.route_group,
                "route_fallbacks": state.route_fallbacks,
            })
        }
    };
    Ok(json!({
        "current": current,
        "generations": generations.iter().map(|(e, cfg, state)| json!({
            "session_id": e.session_id,
            "created_at_ms": cfg.session.created_at_ms,
            "finished_at_ms": state.finished_at_ms.filter(|_| state.is_finished()),
            "outcome": state.outcome.filter(|_| state.is_finished()),
        })).collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod message_status_tests {
    use super::*;
    use MessageProgress::*;

    #[test]
    fn message_status_follows_each_batch_and_only_committed_records() {
        let temp = tempfile::tempdir().unwrap();
        let log = libopendan::session::Worklog::new(temp.path().join("worklog.jsonl"));
        let mut state = SessionState::initial(WorklogBoundary::default(), 0);
        let mut records = String::new();
        for entry in [
            json!({"seq":1, "t":"turn_started", "turn":1, "run_id":"r", "input_seq":1, "at_ms":0,
                "inputs":[{"src":"q","index":1,"kind":"msg","key":"first"}]}),
            json!({"seq":2, "t":"input_batch", "turn":1, "run_id":"r", "input_seq":2, "at_ms":1,
                "inputs":[{"src":"q","index":2,"kind":"msg","key":"joined"},
                          {"src":"q","index":3,"kind":"event","key":"other"}]}),
            json!({"seq":3, "t":"turn_ended", "turn":1, "run_id":"r", "status":"completed", "at_ms":2}),
            json!({"seq":4, "t":"input_rejected", "input":{"src":"q","index":4,"kind":"msg","key":"rejected"},
                "reason":"retracted", "detail":"private"}),
        ] {
            records.push_str(&entry.to_string());
            records.push('\n');
        }
        state.worklog.committed_bytes = records.len() as u64;
        records.push_str("unfinished tail");
        std::fs::write(log.path(), records).unwrap();
        state.run_state = RunState::Waiting;
        state.open_turn = Some(OpenTurn {
            index: 2, run_id: "r".into(), input_seq: 3, hook: None, inputs: vec![],
            has_msg: true, msg_keys: vec!["current".into(), "answer".into()], at_ms: 3,
        });
        for key in ["first", "joined"] {
            assert_eq!(message_progress(&state, &log, key).unwrap(), Some(Completed));
        }
        for key in ["current", "answer"] {
            assert_eq!(message_progress(&state, &log, key).unwrap(), Some(WaitingUser));
        }
        state.watched_tasks.push("tool".into());
        assert_eq!(message_progress(&state, &log, "answer").unwrap(), Some(Running));
        assert_eq!(message_progress(&state, &log, "rejected").unwrap(), Some(Failed { reason: "input_rejected" }));
        assert_eq!(message_progress(&state, &log, "other").unwrap(), None);
    }

    #[tokio::test]
    async fn message_status_only_waits_for_an_open_question_of_its_turn() {
        use libopendan::notify::{LocalNotify, NotifyHost};

        let temp = tempfile::tempdir().unwrap();
        let agent = "did:bns:jarvis";
        let notify = LocalNotify::enable(temp.path(), agent).unwrap();
        let mut req = buckyos_api::NotifySendReq::input("alice", "question", "", vec![], true, "one");
        req.source = Some(buckyos_api::NotifySource {
            session_id: Some("A".into()), turn: Some(2), ..Default::default()
        });
        let question = notify.send(req).await.unwrap();
        let tasks = [question.task_id.unwrap()];
        let mut turn = OpenTurn {
            index: 2, run_id: "r".into(), input_seq: 3, hook: None, inputs: vec![],
            has_msg: true, msg_keys: vec!["current".into()], at_ms: question.created_at_ms,
        };
        assert!(!awaiting_answer(&notify, agent, "B", &turn, &tasks).await.unwrap());
        assert!(!awaiting_answer(&notify, agent, "A", &turn, &["tool".into()]).await.unwrap());
        turn.index = 3;
        assert!(!awaiting_answer(&notify, agent, "A", &turn, &tasks).await.unwrap());
        turn.index = 2;
        assert!(awaiting_answer(&notify, agent, "A", &turn, &tasks).await.unwrap());
        notify.cancel(&question.notify_id, "canceled").await.unwrap();
        assert!(!awaiting_answer(&notify, agent, "A", &turn, &tasks).await.unwrap());
    }
}

#[cfg(test)]
mod route_notice_tests {
    use super::*;

    fn note(kind: RouteFallbackKind, usecase: &str, replaced: Option<&str>) -> RouteFallbackNote {
        RouteFallbackNote {
            kind,
            usecase: usecase.into(),
            model: "small-1@local".into(),
            replaced: replaced.map(str::to_string),
            turn: Some(1),
            at_ms: 1,
        }
    }

    #[test]
    fn the_jarvis_package_names_the_usecase_in_its_language() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/jarvis_agent/agent");
        let zh = OutboundTexts::load(&root, "zh-CN");
        assert_eq!(
            zh.route_notice(&note(RouteFallbackKind::Coverage, "llm.plan", None)).unwrap(),
            "规划没有配置模型，正在使用兜底模型 small-1@local。可在 AI 中心 › 用途 为它选择模型。"
        );
        let en = OutboundTexts::load(&root, "en");
        let text = en
            .route_notice(&note(RouteFallbackKind::Unavailable, "llm.code", Some("big@cloud")))
            .unwrap();
        assert!(text.contains("Coding") && text.contains("big@cloud") && text.contains("small-1@local"), "{text}");
        // A usecase the package does not name shows its id.
        let text = en.route_notice(&note(RouteFallbackKind::Coverage, "image.txt2img", None)).unwrap();
        assert!(text.contains("image.txt2img"), "{text}");
        assert_eq!(OutboundTexts::default().route_notice(&note(RouteFallbackKind::Coverage, "llm.plan", None)), None);
    }

    #[test]
    fn the_jarvis_package_has_every_text_in_every_language() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/jarvis_agent/agent/i18n");
        let texts = |name: &str| -> BTreeMap<String, String> {
            let text = std::fs::read_to_string(dir.join(format!("{name}.toml"))).unwrap();
            toml::from_str::<toml::Table>(&text)
                .unwrap()
                .iter()
                .flat_map(|(table, texts)| {
                    let texts = texts.as_table().unwrap();
                    texts.iter().map(move |(key, text)| (format!("{table}.{key}"), text.as_str().unwrap().to_string()))
                })
                .collect()
        };
        let variables = |text: &str| -> std::collections::BTreeSet<String> {
            text.split('{').skip(1).filter_map(|part| Some(part.split_once('}')?.0.to_string())).collect()
        };
        let english = texts("en");
        for language in ["zh", "zh-TW", "ja", "ko", "fr", "de", "es", "ru", "ar"] {
            let texts = texts(language);
            assert_eq!(texts.keys().collect::<Vec<_>>(), english.keys().collect::<Vec<_>>(), "{language}");
            for (key, text) in &texts {
                assert!(!text.trim().is_empty(), "{language} {key}");
                assert_eq!(variables(text), variables(&english[key]), "{language} {key}");
            }
        }
    }

    #[test]
    fn a_text_a_language_lacks_is_said_in_english() {
        let dir = tempfile::tempdir().unwrap();
        let i18n = dir.path().join("i18n");
        std::fs::create_dir(&i18n).unwrap();
        std::fs::write(i18n.join("en.toml"), "[outbound]\nstopped = \"Stopped.\"\nfinished = \"Done.\"\n[usecase]\nllm_chat = \"Chat\"\ndecision = \"Decisions\"\n").unwrap();
        std::fs::write(i18n.join("zh.toml"), "[outbound]\nstopped = \"已停止。\"\nfinished = \"\"\n[usecase]\nllm_chat = \"对话\"\n").unwrap();
        for (language, stopped, chat) in [("zh-CN", "已停止。", "对话"), ("zh", "已停止。", "对话"), ("ja", "Stopped.", "Chat")] {
            let texts = OutboundTexts::load(dir.path(), language);
            assert_eq!(texts.stopped.as_deref(), Some(stopped), "{language}");
            assert_eq!(texts.finished.as_deref(), Some("Done."), "{language}");
            assert_eq!(texts.accepted, None);
            assert_eq!((texts.usecases["llm_chat"].as_str(), texts.usecases["decision"].as_str()), (chat, "Decisions"));
        }
    }

    struct Owner(&'static str);

    #[async_trait]
    impl libopendan::notify::NotifyHost for Owner {
        async fn send(&self, _: buckyos_api::NotifySendReq) -> libopendan::Result<buckyos_api::NotifyView> {
            unreachable!()
        }
        async fn owner_locale(&self) -> &'static str {
            self.0
        }
        async fn state(&self, _: &str) -> libopendan::Result<buckyos_api::NotifyView> {
            unreachable!()
        }
        async fn list(&self, _: buckyos_api::NotifyListReq) -> libopendan::Result<Vec<buckyos_api::NotifyView>> {
            unreachable!()
        }
        async fn cancel(&self, _: &str, _: &str) -> libopendan::Result<buckyos_api::NotifyView> {
            unreachable!()
        }
        async fn answer(
            &self,
            _: &str,
            _: buckyos_api::NotifyAnswer,
            _: Option<libopendan::notify::NotifyVia>,
        ) -> libopendan::Result<buckyos_api::NotifyView> {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn the_agent_speaks_its_owners_language_unless_it_names_one() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/jarvis_agent/agent");
        let mut texts = AgentTexts { agent_root: root, language: None, notify: Some(Arc::new(Owner("ja"))) };
        assert_eq!(texts.outbound().await.stopped.as_deref(), Some("停止しました。"));
        texts.language = Some("zh".into());
        assert_eq!(texts.outbound().await.stopped.as_deref(), Some("已停止。"));
        texts = AgentTexts { language: None, notify: None, ..texts };
        assert_eq!(texts.outbound().await.stopped.as_deref(), Some("Stopped."));
    }
}
