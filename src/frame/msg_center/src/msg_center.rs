use crate::app_conversation::{AppAdmission, AppSubmission, APP_SEND_SCOPE};
use crate::contact_mgr::{ContactMgr, ZoneUserContactSeed};
use crate::msg_box_db::{IdempotencyCommitOutcome, IdempotencyStoredResult, MsgBoxDbMgr};
use crate::msg_tunnel::{EditCapability, TunnelIngressHandler, INGRESS_PRINCIPAL_KEY};
use crate::owner_session::TokenVerifierSlot;
use async_trait::async_trait;
use buckyos_api::{
    get_buckyos_api_runtime, AccessDecision, AccessGroupLevel, AccountBinding, Contact,
    ContactPatch, ContactQuery, DefaultSession, DeliveryEnvelope, DeliveryError, DeliveryRecord,
    DeliveryRecordWithObject, DeliveryReportResult, DeliverySnapshot, DeliveryState,
    DispatchResult, GrantTemporaryAccessResult, ImportContactEntry, ImportReport, IngressContext,
    KEventClient, MailboxAddress, MailboxKind, MailboxRecord, MailboxRecordPage,
    MailboxRecordWithObject, MsgCenterCreateSessionReq, MsgCenterHandler,
    MsgCenterGetDefaultSessionReq, MsgCenterListConversationsReq, MsgCenterSetDefaultSessionReq,
    MsgEditCapability,
    MsgReceiptObj, OwnerSessionState, PeerConversations, PostSendDelivery, PostSendResult, ReadReceiptState,
    RecipientState, SessionDeliveryOverall, SessionDeliveryTarget, SessionDeliveryView,
    SessionLifecycle, SessionListLifecycleFilter, SessionListOrder, SessionMessageDirection,
    SessionMessageItem, SessionMessagePage, SessionSummaryPage,
    SetGroupSubscribersResult, TransportKind, UiSessionStateEntry,
};
use kRPC::{RPCContext, RPCErrors};
use log::{info, warn};
use name_lib::DID;
use ndn_lib::{MsgObjKind, MsgObject, MsgRelType, NamedObject, ObjId};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock, RwLock};
use tokio::sync::Notify;

const DEFAULT_PEEK_LIMIT: usize = 20;
const MAX_PEEK_LIMIT: usize = 200;
const DEFAULT_LIST_LIMIT: usize = 50;
const MAX_LIST_LIMIT: usize = 500;
const DEFAULT_READ_RECEIPT_LIMIT: usize = 100;
const MAX_READ_RECEIPT_LIMIT: usize = 1000;
const MAX_DELIVERY_RETRY: u32 = 5;
/// SENDING rows older than this are reclaimed by the sweep (executor crash).
const DELIVERY_SENDING_LEASE_MS: u64 = 60_000;
const DELIVERY_RETRY_BASE_MS: u64 = 2_000;
const DELIVERY_RETRY_MAX_MS: u64 = 300_000;
const PRIVATE_EDIT_REDACT_SCAN_PAGE: usize = 200;
const IDEMPOTENCY_SCOPE_DISPATCH: &str = "dispatch";
const IDEMPOTENCY_SCOPE_POST_SEND: &str = "post_send";
const IDEMPOTENCY_TTL_MS: u64 = 30 * 24 * 60 * 60 * 1000;
const IDEMPOTENCY_SWEEP_INTERVAL_MS: u64 = 60 * 60 * 1000;
const IDEMPOTENCY_BUCKET_MAX_ROWS: u64 = 3_000;
const IDEMPOTENCY_BUCKET_TARGET_ROWS: u64 = 2_000;
const IDEMPOTENCY_GLOBAL_MAX_ROWS: u64 = 100_000;
const IDEMPOTENCY_GLOBAL_TARGET_ROWS: u64 = 80_000;
const IDEMPOTENCY_GLOBAL_SWEEP_BATCH_ROWS: u64 = 10_000;

static DELIVERY_QUEUE_WAKE: Notify = Notify::const_new();

/// The account records of this Zone as the last zone sync saw them
/// (product/users_and_agents/UserType.md).
#[derive(Debug, Default, Clone)]
pub(crate) struct ZoneAccounts {
    /// Active accounts with a personal inbox (Admin, User): the local
    /// recipients among the Zone's users.
    pub(crate) recipients: HashSet<String>,
    /// Every account record's DID, whatever its type or state.
    pub(crate) dids: HashSet<String>,
    /// Every account name: `<name>.<zone host>` is an account DID as well.
    pub(crate) names: HashSet<String>,
    /// Account DID → user id. Both are stable: the DID comes from the
    /// account's `users/<id>/doc` and user ids are never reused.
    pub(crate) user_ids: HashMap<String, String>,
}

#[derive(Debug, Default)]
pub(crate) struct MessageCenterState {
    messages: HashMap<String, MsgObject>,
    receipts: HashMap<String, MsgReceiptObj>,
}

/// Registry entry for a registered message tunnel: maps the stable
/// `tunnel_instance_id` (embedded in shadow endpoint DIDs) to the tunnel's
/// `transport_did` (the DELIVERY_QUEUE owner) and its platform.
#[derive(Clone, Debug)]
pub(crate) struct TunnelRegistryEntry {
    pub(crate) transport_did: DID,
    pub(crate) platform: String,
}

#[derive(Clone, Debug)]
pub struct MessageCenter {
    state: Arc<RwLock<MessageCenterState>>,
    pub(crate) contact_mgr: ContactMgr,
    pub(crate) groups: crate::group_store::GroupStore,
    pub(crate) msg_box_db: MsgBoxDbMgr,
    /// tunnel_instance_id -> (transport_did, platform).
    tunnel_registry: Arc<RwLock<HashMap<String, TunnelRegistryEntry>>>,
    /// transport_did -> edit capability declared by that delivery executor.
    edit_capabilities: Arc<RwLock<HashMap<String, EditCapability>>>,
    /// DIDs hosted by this zone (zone users / agents / hosted groups): the
    /// message hub delivers to them natively via local dispatch.
    local_recipients: Arc<RwLock<HashSet<String>>>,
    /// Account records of the Zone: which users are local recipients.
    zone_accounts: Arc<RwLock<ZoneAccounts>>,
    /// Transport DID of the MessageHub executor. Unset means shareable-DID
    /// targets cannot be planned (post_send fails them with a clear reason
    /// instead of parking records in a queue nobody consumes).
    message_hub_did: Arc<OnceLock<DID>>,
    pub(crate) cyfs_dispatch: Arc<RwLock<crate::cyfs_dispatch::CyfsDispatchSettings>>,
    /// Session token verifier used to derive the caller identity for
    /// owner-scoped authorization (see `owner_session.rs`).
    pub(crate) token_verifier: Arc<TokenVerifierSlot>,
    /// System Notify (`notify.rs`).
    pub(crate) notifies: crate::notify::NotifyStore,
    pub(crate) notify_tasks: Arc<crate::notify::NotifyTasksSlot>,
    pub(crate) notify_identity: Arc<RwLock<Option<(DID, Option<String>)>>>,
    pub(crate) notify_lock: Arc<tokio::sync::Mutex<()>>,
    pub(crate) app_request_locks: Arc<[tokio::sync::Mutex<()>; 64]>,
    /// Changes of the owners' default sessions (`default_session.rs`).
    pub(crate) default_lock: Arc<tokio::sync::Mutex<()>>,
    /// DID → Zone / profile / signing device Zone (`network_directory.rs`).
    pub(crate) directory: Arc<crate::network_directory::DirectorySlot>,
    /// OOD device key used to sign native messages of this Zone's users.
    pub(crate) zone_signer: Arc<crate::network_directory::ZoneSignerSlot>,
    /// Documents behind signing keys and custody (`buckyos_api::check_custody`).
    pub(crate) custody: Arc<crate::network_directory::CustodySlot>,
    /// Logins and requests into other Zones (`buckyos_api::CrossZoneClient`).
    pub(crate) cross_zone: Arc<crate::network_directory::CrossZoneSlot>,
    /// Serializes friend request state changes (`friend_service.rs`).
    pub(crate) friend_lock: Arc<tokio::sync::Mutex<()>>,
    /// Unauthenticated signed ingress per sender: (window start, count).
    pub(crate) ingress_budget: Arc<std::sync::Mutex<HashMap<String, (u64, u32)>>>,
    /// Where stored messages and their attachments are bound (`buckets.rs`).
    pub(crate) buckets: Arc<crate::buckets::BucketSlot>,
    /// Attachments being fetched from senders' Zones (`remote_attachment.rs`).
    pub(crate) remote_fetches: Arc<crate::remote_attachment::RemoteFetches>,
}

impl MessageCenter {
    /// Resolve the msg-center rdb instance from the service spec and build a
    /// MessageCenter. Both `ContactMgr` and the msg-box share the same pool.
    pub async fn open_from_service_spec() -> std::result::Result<Self, RPCErrors> {
        let msg_box_db = MsgBoxDbMgr::open_from_service_spec().await?;
        Self::open_with_db(msg_box_db).await
    }

    /// Build a MessageCenter that reuses an already-opened `MsgBoxDbMgr`.
    pub async fn open_with_db(msg_box_db: MsgBoxDbMgr) -> std::result::Result<Self, RPCErrors> {
        let contact_mgr = ContactMgr::new_with_msg_box(msg_box_db.clone()).await?;
        let groups = crate::group_store::GroupStore::open(msg_box_db.clone()).await?;
        let notifies = crate::notify::NotifyStore::open(msg_box_db.clone()).await?;
        let hosted = groups
            .list()
            .await?
            .into_iter()
            .filter(|g| g.lifecycle != "deleted")
            .map(|g| g.group_did.to_string())
            .collect();
        Ok(Self {
            groups,
            state: Arc::new(RwLock::new(MessageCenterState::default())),
            contact_mgr,
            msg_box_db,
            tunnel_registry: Arc::new(RwLock::new(HashMap::new())),
            edit_capabilities: Arc::new(RwLock::new(HashMap::new())),
            local_recipients: Arc::new(RwLock::new(hosted)),
            zone_accounts: Arc::new(RwLock::new(ZoneAccounts::default())),
            message_hub_did: Arc::new(OnceLock::new()),
            cyfs_dispatch: Arc::new(RwLock::new(Default::default())),
            token_verifier: Arc::new(TokenVerifierSlot::default()),
            notifies,
            notify_tasks: Arc::new(crate::notify::NotifyTasksSlot::default()),
            notify_identity: crate::notify::notify_identity_slot(),
            notify_lock: Arc::new(tokio::sync::Mutex::new(())),
            app_request_locks: Arc::new(std::array::from_fn(|_| tokio::sync::Mutex::new(()))),
            default_lock: Arc::new(tokio::sync::Mutex::new(())),
            directory: Arc::new(Default::default()),
            zone_signer: Arc::new(Default::default()),
            custody: Arc::new(Default::default()),
            cross_zone: Arc::new(Default::default()),
            friend_lock: Arc::new(tokio::sync::Mutex::new(())),
            ingress_budget: Arc::new(std::sync::Mutex::new(HashMap::new())),
            buckets: Arc::new(Default::default()),
            remote_fetches: Arc::new(Default::default()),
        })
    }

    /// Register a message-tunnel route so `post_send` can map a shadow
    /// endpoint DID's `tunnel_instance_id` back to the tunnel's transport DID.
    /// Duplicate instance ids are a configuration error and must fail loudly
    /// (never silently overwrite): shadow DID stability depends on it.
    pub fn register_tunnel(
        &self,
        tunnel_instance_id: String,
        transport_did: DID,
        platform: String,
    ) -> std::result::Result<(), RPCErrors> {
        let tunnel_instance_id = tunnel_instance_id.trim().to_string();
        if tunnel_instance_id.is_empty() {
            return Err(RPCErrors::ParseRequestError(
                "tunnel_instance_id cannot be empty".to_string(),
            ));
        }
        let mut registry = self.tunnel_registry.write().unwrap();
        if registry.contains_key(&tunnel_instance_id) {
            return Err(RPCErrors::ReasonError(format!(
                "tunnel_instance_id '{}' is already registered; duplicate tunnel instance ids are forbidden",
                tunnel_instance_id
            )));
        }
        registry.insert(
            tunnel_instance_id,
            TunnelRegistryEntry {
                transport_did,
                platform,
            },
        );
        Ok(())
    }

    /// Drop all tunnel routes (settings reload rebuilds the registry).
    pub fn clear_tunnel_registry(&self) {
        self.tunnel_registry.write().unwrap().clear();
    }

    pub(crate) fn lookup_tunnel_route(
        &self,
        tunnel_instance_id: &str,
    ) -> Option<TunnelRegistryEntry> {
        self.tunnel_registry
            .read()
            .unwrap()
            .get(tunnel_instance_id)
            .cloned()
    }

    /// Record what a delivery executor declares about editing delivered
    /// messages. An executor that never declared anything is "unknown".
    pub fn declare_edit_capability(&self, transport_did: &DID, capability: EditCapability) {
        self.edit_capabilities
            .write()
            .unwrap()
            .insert(transport_did.to_string(), capability);
    }

    /// Install the MessageHub transport DID (start-up wiring).
    pub fn set_message_hub_did(&self, transport_did: DID) {
        let _ = self.message_hub_did.set(transport_did);
    }

    pub fn message_hub_did(&self) -> Option<DID> {
        self.message_hub_did.get().cloned()
    }

    /// Mark DIDs as hosted by this zone (zone users, agents, hosted groups).
    pub fn register_local_recipients<I: IntoIterator<Item = DID>>(&self, dids: I) {
        let mut guard = self.local_recipients.write().unwrap();
        for did in dids {
            guard.insert(did.to_string());
        }
    }

    /// Registered explicitly (Agents from the Zone sync, hosted groups, the
    /// Zone's users with a personal inbox); the agreed native receive path
    /// serves only these.
    pub(crate) fn is_registered_recipient(&self, did: &DID) -> bool {
        let did = did.to_string();
        self.local_recipients.read().unwrap().contains(&did)
            || self.zone_accounts.read().unwrap().recipients.contains(&did)
    }

    /// Replace what the Zone's account records say (zone sync).
    pub(crate) fn set_zone_accounts(&self, accounts: ZoneAccounts) {
        *self.zone_accounts.write().unwrap() = accounts;
    }

    /// An account record of this Zone, by DID or as `<name>.<zone host>`.
    pub(crate) fn is_zone_account(&self, did: &DID) -> bool {
        let accounts = self.zone_accounts.read().unwrap();
        if accounts.dids.contains(&did.to_string()) {
            return true;
        }
        let Ok(runtime) = get_buckyos_api_runtime() else {
            return false;
        };
        let zone_host = runtime.zone_id.to_host_name();
        did.to_host_name()
            .strip_suffix(&format!(".{zone_host}"))
            .is_some_and(|name| accounts.names.contains(name))
    }

    /// Session Only guests (restricted sessions) do not upload media in the
    /// first phase (SSO-12): their messages reference no objects.
    pub(crate) fn refuse_guest_attachments(
        caller: Option<&crate::owner_session::CallerIdentity>,
        msg: &MsgObject,
    ) -> std::result::Result<(), RPCErrors> {
        match caller.filter(|caller| caller.restricted()) {
            Some(caller) if !crate::buckets::attachment_ids(msg).is_empty() => {
                Err(crate::owner_session::gate_denial(
                    buckyos_api::DenyReason::SessionKindNotAllowed,
                    &caller.user_id,
                ))
            }
            _ => Ok(()),
        }
    }

    /// A restricted visitor removed from, banned in or never admitted to the
    /// Session gets a D-4 denial instead of a rejected post, so its page
    /// stops; the full checks run when the message is accepted.
    async fn require_guest_session(
        &self,
        caller: &crate::owner_session::CallerIdentity,
        actor: &crate::group_types::GroupActor,
        msg: &MsgObject,
    ) -> std::result::Result<(), RPCErrors> {
        let group = self
            .groups
            .load(&msg.to[0])
            .await?
            .ok_or_else(crate::group_types::missing);
        match group.and_then(|g| g.require_session(actor, msg.to_session.as_deref(), false)) {
            Err(RPCErrors::NoPermission(reason)) => Err(
                crate::owner_session::restricted_group_denial(&caller.user_id, reason),
            ),
            result => result,
        }
    }

    /// Whether `did` gets personal records here (INBOX, SENT, owner sessions,
    /// a delivered notice). The synced snapshot decides for what it knows; a
    /// DID under the Zone host it does not know may be an account created
    /// since the last sync and counts only when its settings, read now, say
    /// Active Admin or User. An answer that cannot be read creates nothing.
    pub(crate) async fn is_personal_recipient(&self, did: &DID) -> bool {
        if self.is_registered_recipient(did) {
            return true;
        }
        if !self.is_local_recipient(did) {
            return false;
        }
        let zone_host = get_buckyos_api_runtime()
            .map(|runtime| runtime.zone_id.to_host_name())
            .unwrap_or_default();
        self.unsynced_account_is_personal(did, &zone_host).await
    }

    /// `did` is local by its host name only: an account named by its first
    /// labels (`<user_id>.<zone host>`) has a personal inbox only as an Active
    /// Admin or User; no account of that name is an Agent or an alias.
    pub(crate) async fn unsynced_account_is_personal(&self, did: &DID, zone_host: &str) -> bool {
        let host = did.to_host_name();
        let Some(user_id) = host
            .strip_suffix(&format!(".{zone_host}"))
            .filter(|user_id| !zone_host.is_empty() && !user_id.is_empty())
        else {
            return true;
        };
        match self.token_verifier.get().account_settings(user_id).await {
            Ok(None) => true,
            Ok(Some(settings)) => {
                settings.is_active() && settings.user_type.can_receive_direct_messages()
            }
            Err(error) => {
                warn!("read account {} failed; no personal records: {}", user_id, error);
                false
            }
        }
    }

    /// An account of this Zone without a personal inbox, by the snapshot or,
    /// for a local DID the snapshot does not know, by its settings now.
    pub(crate) async fn lacks_personal_inbox(&self, did: &DID) -> bool {
        self.is_account_without_inbox(did)
            || (self.is_local_recipient(did) && !self.is_personal_recipient(did).await)
    }

    /// The user id of an account of this Zone by its DID.
    pub(crate) fn zone_account_user_id(&self, did: &DID) -> Option<String> {
        self.zone_accounts
            .read()
            .unwrap()
            .user_ids
            .get(&did.to_string())
            .cloned()
    }

    /// An account of this Zone that cannot receive direct messages: it takes
    /// part through group sessions only.
    pub(crate) fn is_account_without_inbox(&self, did: &DID) -> bool {
        !self.is_registered_recipient(did) && self.is_zone_account(did)
    }

    /// An identity this Zone holds custody of: a local recipient or any of its
    /// accounts (a Limited account has no inbox but is still signed for).
    pub(crate) fn is_hosted_identity(&self, did: &DID) -> bool {
        self.is_local_recipient(did) || self.is_zone_account(did)
    }

    /// This Zone's DID: the runtime's, else the configured receive Zone's host.
    pub(crate) fn local_zone_did(&self) -> Option<DID> {
        buckyos_api::get_buckyos_api_runtime()
            .ok()
            .map(|runtime| runtime.zone_id.clone())
            .filter(DID::is_valid)
            .or_else(|| {
                self.cyfs_dispatch
                    .read()
                    .unwrap()
                    .target_zone
                    .as_deref()
                    .map(|host| DID::new("web", host))
            })
    }

    /// Is this DID hosted by this zone? True for registered recipients, the
    /// zone DID and other DIDs under the zone host (`<agent>.<zone>`,
    /// `telegram.<zone>` aliases). An account of the Zone is local only with a
    /// personal inbox (Admin, User), never by its host name.
    pub fn is_local_recipient(&self, did: &DID) -> bool {
        if self.is_registered_recipient(did) {
            return true;
        }
        if self.is_zone_account(did) {
            return false;
        }
        let Ok(runtime) = get_buckyos_api_runtime() else {
            return false;
        };
        let zone = &runtime.zone_id;
        if zone == did {
            return true;
        }
        let zone_host = zone.to_host_name();
        if zone_host.is_empty() {
            return false;
        }
        let target_host = did.to_host_name();
        target_host == zone_host || target_host.ends_with(&format!(".{}", zone_host))
    }

    fn is_zone_user_contact(contact: &Contact) -> bool {
        contact
            .tags
            .iter()
            .any(|tag| tag == buckyos_api::CONTACT_TAG_ZONE_USER)
    }

    /// A user (not a service) reading the system scope.
    async fn user_reads_system_scope(
        &self,
        ctx: &RPCContext,
        owner: Option<&DID>,
    ) -> std::result::Result<bool, RPCErrors> {
        if owner.is_some() {
            return Ok(false);
        }
        Ok(self.caller_identity(ctx).await?.is_some_and(|caller| {
            caller.principal_kind == buckyos_api::TokenPrincipalKind::User
        }))
    }

    /// What the owner's address book shows of a contact: an owner that may
    /// not change its address book sees only the projected Zone users.
    pub(crate) fn contact_visible(&self, owner: Option<&DID>, contact: &Contact) -> bool {
        owner.map_or(true, |owner| self.contact_mgr.owner_can_edit(owner))
            || !contact.projected_from.is_empty()
    }

    /// Write Zone user contacts into one store (system scope, an Agent's
    /// store). Users' own address books get Zone users by projection instead.
    pub async fn upsert_zone_user_contacts(
        &self,
        contacts: Vec<ZoneUserContactSeed>,
        owner: Option<DID>,
    ) -> std::result::Result<usize, RPCErrors> {
        self.contact_mgr
            .upsert_zone_user_contacts(contacts, owner)
            .await
    }

    /// Signed messages that arrive without a Bearer token: at most
    /// `INGRESS_BUDGET_PER_MINUTE` per sender and minute.
    pub(crate) fn take_ingress_budget(&self, sender: &DID) -> bool {
        const INGRESS_BUDGET_PER_MINUTE: u32 = 30;
        const WINDOW_MS: u64 = 60_000;
        let now = Self::now_ms();
        let mut budget = self.ingress_budget.lock().unwrap();
        if budget.len() > 10_000 {
            budget.retain(|_, (start, _)| now.saturating_sub(*start) < WINDOW_MS);
        }
        let entry = budget.entry(sender.to_string()).or_insert((now, 0));
        if now.saturating_sub(entry.0) >= WINDOW_MS {
            *entry = (now, 0);
        }
        entry.1 += 1;
        entry.1 <= INGRESS_BUDGET_PER_MINUTE
    }

    pub(crate) fn now_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    }

    fn idempotency_expires_at(now_ms: u64) -> Option<u64> {
        Some(now_ms.saturating_add(IDEMPOTENCY_TTL_MS))
    }

    fn with_state_read<T, F>(&self, f: F) -> std::result::Result<T, RPCErrors>
    where
        F: FnOnce(&MessageCenterState) -> std::result::Result<T, RPCErrors>,
    {
        let guard = self
            .state
            .read()
            .map_err(|_| RPCErrors::ReasonError("message center read lock poisoned".to_string()))?;
        f(&guard)
    }

    pub(crate) fn with_state_write<T, F>(&self, f: F) -> std::result::Result<T, RPCErrors>
    where
        F: FnOnce(&mut MessageCenterState) -> std::result::Result<T, RPCErrors>,
    {
        let mut guard = self.state.write().map_err(|_| {
            RPCErrors::ReasonError("message center write lock poisoned".to_string())
        })?;
        f(&mut guard)
    }

    async fn load_dispatch_idempotency(
        &self,
        owner_scope: &str,
        key: &str,
    ) -> std::result::Result<Option<DispatchResult>, RPCErrors> {
        let now_ms = Self::now_ms();
        let stored: Option<IdempotencyStoredResult<DispatchResult>> = self
            .msg_box_db
            .get_idempotency_result(IDEMPOTENCY_SCOPE_DISPATCH, owner_scope, key, now_ms)
            .await?;
        Ok(stored.map(|stored| stored.result))
    }

    async fn load_post_send_idempotency(
        &self,
        owner_scope: &str,
        key: &str,
    ) -> std::result::Result<Option<PostSendResult>, RPCErrors> {
        let now_ms = Self::now_ms();
        let stored: Option<IdempotencyStoredResult<PostSendResult>> = self
            .msg_box_db
            .get_idempotency_result(IDEMPOTENCY_SCOPE_POST_SEND, owner_scope, key, now_ms)
            .await?;
        Ok(stored.map(|stored| stored.result))
    }

    pub async fn sweep_expired_idempotency(&self) {
        let now_ms = Self::now_ms();
        let bucket_deleted = match self
            .msg_box_db
            .sweep_expired_idempotency_buckets_by_capacity(
                now_ms,
                IDEMPOTENCY_BUCKET_MAX_ROWS,
                IDEMPOTENCY_BUCKET_TARGET_ROWS,
            )
            .await
        {
            Ok(deleted) => deleted,
            Err(error) => {
                warn!("msg_center idempotency bucket sweep failed: {}", error);
                0
            }
        };
        let mut global_deleted = 0_u64;
        let mut continue_to_target = false;
        loop {
            match self
                .msg_box_db
                .sweep_expired_idempotency_global_by_capacity(
                    now_ms,
                    IDEMPOTENCY_GLOBAL_MAX_ROWS,
                    IDEMPOTENCY_GLOBAL_TARGET_ROWS,
                    IDEMPOTENCY_GLOBAL_SWEEP_BATCH_ROWS,
                    continue_to_target,
                )
                .await
            {
                Ok((deleted, remaining_rows)) => {
                    global_deleted = global_deleted.saturating_add(deleted);
                    if remaining_rows <= IDEMPOTENCY_GLOBAL_TARGET_ROWS
                        || deleted < IDEMPOTENCY_GLOBAL_SWEEP_BATCH_ROWS
                    {
                        break;
                    }
                    continue_to_target = true;
                    tokio::task::yield_now().await;
                }
                Err(error) => {
                    warn!("msg_center idempotency global sweep failed: {}", error);
                    break;
                }
            }
        }
        let deleted = bucket_deleted.saturating_add(global_deleted);
        if deleted > 0 {
            info!(
                "msg_center idempotency sweep deleted {} expired rows",
                deleted
            );
        }
    }

    pub fn start_idempotency_sweep(&self) {
        let center = self.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_millis(
                IDEMPOTENCY_SWEEP_INTERVAL_MS,
            ));
            loop {
                ticker.tick().await;
                center.sweep_expired_idempotency().await;
            }
        });
    }

    fn sanitize_token(raw: &str) -> String {
        let mut output = String::with_capacity(raw.len());
        let mut prev_dash = false;
        for ch in raw.chars() {
            if ch.is_ascii_alphanumeric() {
                output.push(ch.to_ascii_lowercase());
                prev_dash = false;
            } else if !prev_dash {
                output.push('-');
                prev_dash = true;
            }
        }

        let trimmed = output.trim_matches('-');
        if trimmed.is_empty() {
            "default".to_string()
        } else {
            trimmed.chars().take(80).collect()
        }
    }

    fn box_kind_name(box_kind: &MailboxKind) -> &'static str {
        match box_kind {
            MailboxKind::Inbox => "INBOX",
            MailboxKind::Sent => "SENT",
            MailboxKind::GroupInbox => "GROUP_INBOX",
            MailboxKind::RequestBox => "REQUEST_BOX",
        }
    }

    /// Always go through the runtime: it owns the single process-wide client
    /// and decides which transport this deployment uses.
    async fn get_kevent_client() -> Option<KEventClient> {
        let runtime = match get_buckyos_api_runtime() {
            Ok(runtime) => runtime,
            Err(err) => {
                warn!("msg_center kevent client unavailable: {}", err);
                return None;
            }
        };
        match runtime.get_kevent_client().await {
            Ok(client) => Some(client),
            Err(err) => {
                warn!("msg_center kevent client unavailable: {:?}", err);
                None
            }
        }
    }

    pub(crate) fn publish_event(event_id: String, payload: Value) {
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let Some(client) = Self::get_kevent_client().await else {
                    return;
                };
                if let Err(err) = client.pub_event(&event_id, payload).await {
                    warn!(
                        "publish msg_center changed event failed: event_id={}, err={:?}",
                        event_id, err
                    );
                }
            });
        } else {
            warn!(
                "skip msg_center changed event without tokio runtime: event_id={}",
                event_id
            );
        }
    }

    pub(crate) fn publish_box_changed_event(record: &MailboxRecord, operation: &str) {
        let event_ids = record.mailbox.box_event_ids(record.box_kind.clone());
        let payload = json!({
            "operation": operation,
            "owner": record.owner.to_string(),
            "box_kind": Self::box_kind_name(&record.box_kind),
            "box_id": event_ids.first(),
            "mailbox": record.mailbox,
            "record_id": record.record_id.clone(),
            "msg_id": record.msg_id.to_string(),
            "state": record.state,
            "session_id": record.session_id.clone(),
            "updated_at_ms": record.updated_at_ms,
        });
        for event_id in event_ids {
            Self::publish_event(event_id, payload.clone());
        }
    }

    pub(crate) fn delivery_queue_wake() -> &'static Notify {
        &DELIVERY_QUEUE_WAKE
    }

    pub(crate) fn publish_delivery_changed_event(record: &DeliveryRecord, operation: &str) {
        if operation == "enqueue" {
            DELIVERY_QUEUE_WAKE.notify_one();
        }
        let event_id = buckyos_api::delivery_changed_event_id(&record.envelope.transport_did);
        let payload = json!({
            "operation": operation,
            "transport_did": record.envelope.transport_did.to_string(),
            "delivery_id": record.delivery_id.clone(),
            "msg_id": record.envelope.msg_id.to_string(),
            "target_did": record.envelope.target_did.to_string(),
            "state": record.state,
            "attempts": record.attempts,
            "updated_at_ms": record.updated_at_ms,
        });
        Self::publish_event(event_id, payload);
    }

    fn clamp_limit(limit: Option<usize>, default: usize, max: usize) -> usize {
        limit.unwrap_or(default).clamp(1, max)
    }

    fn clamp_offset(offset: Option<u64>) -> usize {
        let raw = offset.unwrap_or(0);
        if raw > usize::MAX as u64 {
            usize::MAX
        } else {
            raw as usize
        }
    }

    fn dedupe_dids(values: Vec<DID>) -> Vec<DID> {
        let mut result = Vec::with_capacity(values.len());
        let mut visited = HashSet::new();
        for did in values {
            let key = did.to_string();
            if visited.insert(key) {
                result.push(did);
            }
        }
        result
    }

    pub(crate) fn is_group_message(msg: &MsgObject) -> bool {
        msg.kind == MsgObjKind::GroupMsg
    }

    /// MsgObject v2 ingress rules (`CYFS 标准对象` §16): object-level validity,
    /// plus the transition rule of Self-Host-Groupv2 §2.5: a group message that
    /// carries `thread.topic` without `to_session` is rejected, so an old client
    /// cannot write a message meant for a named session into the default one.
    pub(crate) fn validate_ingress_message(msg: &MsgObject) -> std::result::Result<(), RPCErrors> {
        msg.validate().map_err(|error| {
            RPCErrors::ParseRequestError(format!("invalid MsgObject: {}", error))
        })?;
        if Self::is_group_message(msg) && msg.to_session.is_none() && msg.thread.topic.is_some() {
            return Err(RPCErrors::ParseRequestError(
                "missing-to-session: group message carries thread.topic but no to_session"
                    .to_string(),
            ));
        }
        Ok(())
    }

    /// Group messages carry `from = actor, to = group`; a group message
    /// without a group target is malformed (the legacy `from` fallback for old
    /// persisted records was removed in beta2.2).
    fn group_did_from_message(msg: &MsgObject) -> std::result::Result<DID, RPCErrors> {
        msg.to.first().cloned().ok_or_else(|| {
            RPCErrors::ParseRequestError(
                "group message requires the group DID in msg.to (from=actor, to=group)".to_string(),
            )
        })
    }

    fn ingress_snapshot(ingress_ctx: Option<&IngressContext>) -> Option<IngressContext> {
        let ctx = ingress_ctx?;
        let is_empty = ctx.transport_did.is_none()
            && ctx.platform.is_none()
            && ctx.chat_id.is_none()
            && ctx.source_account_id.is_none()
            && ctx.context_id.is_none()
            && ctx.extra.is_none();
        if is_empty {
            None
        } else {
            Some(ctx.clone())
        }
    }

    fn normalize_non_empty(value: Option<&str>) -> Option<String> {
        value
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| value.to_string())
    }

    pub(crate) fn dispatch_idempotency_retention_key(
        msg: &MsgObject,
        ingress: Option<&IngressContext>,
    ) -> String {
        if let Some(ctx) = ingress {
            let platform = Self::normalize_non_empty(ctx.platform.as_deref())
                .unwrap_or_else(|| "unknown".to_string());
            let tunnel_account = ctx
                .extra
                .as_ref()
                .and_then(|extra| extra.get("tunnel_account_id"))
                .and_then(Value::as_str)
                .and_then(|value| Self::normalize_non_empty(Some(value)))
                .or_else(|| ctx.transport_did.as_ref().map(|did| did.to_string()))
                .unwrap_or_else(|| "unknown".to_string());
            let session = Self::normalize_non_empty(ctx.chat_id.as_deref())
                .or_else(|| Self::normalize_non_empty(msg.to_session.as_deref()))
                .or_else(|| Self::normalize_non_empty(ctx.context_id.as_deref()))
                .unwrap_or_else(|| "unknown".to_string());
            return format!("dispatch:{}:{}:{}", platform, tunnel_account, session);
        }

        if let Some(session) = Self::normalize_non_empty(msg.to_session.as_deref()) {
            return format!("dispatch:session:{}", session);
        }
        if Self::is_group_message(msg) {
            return msg
                .to
                .first()
                .map(|group| format!("dispatch:group:{}", group.to_string()))
                .unwrap_or_else(|| format!("dispatch:sender:{}", msg.from.to_string()));
        }
        format!("dispatch:sender:{}", msg.from.to_string())
    }

    fn dispatch_idempotency_owner_scope(
        msg: &MsgObject,
        ingress: Option<&IngressContext>,
    ) -> String {
        if let Some(owner) = ingress.and_then(|ctx| ctx.contact_mgr_owner.as_ref()) {
            return owner.to_string();
        }
        let mut targets = msg.to.iter().map(|did| did.to_string()).collect::<Vec<_>>();
        targets.sort();
        targets.dedup();
        if targets.is_empty() {
            return msg.from.to_string();
        }
        let mut hasher = Sha256::new();
        for target in targets {
            hasher.update(target.as_bytes());
            hasher.update([0]);
        }
        format!("targets:{}", hex::encode(hasher.finalize()))
    }

    fn post_send_idempotency_owner_scope(
        msg: &MsgObject,
    ) -> std::result::Result<String, RPCErrors> {
        MailboxAddress::new(
            msg.from.clone(),
            Self::derive_session_id(&MailboxKind::Sent, msg),
        )
        .map(|address| address.to_string())
        .map_err(RPCErrors::ParseRequestError)
    }

    fn post_send_idempotency_retention_key(msg: &MsgObject) -> String {
        if let Some(session) = Self::normalize_non_empty(msg.to_session.as_deref()) {
            return format!("post_send:{}:{}", msg.from.to_string(), session);
        }
        format!("post_send:{}", msg.from.to_string())
    }

    fn normalize_ui_session_arg(
        label: &str,
        value: &str,
    ) -> std::result::Result<String, RPCErrors> {
        Self::normalize_non_empty(Some(value))
            .ok_or_else(|| RPCErrors::ReasonError(format!("{} cannot be empty", label)))
    }

    fn extract_session_id_from_value(payload: &Value) -> Option<String> {
        for pointer in [
            "/session_id",
            "/thread_key",
            "/owner_session_id",
            "/payload/session_id",
            "/payload/thread_key",
            "/payload/owner_session_id",
            "/payload/payload/session_id",
            "/payload/payload/thread_key",
            "/msg_payload/session_id",
            "/msg_payload/thread_key",
            "/msg/thread_key",
            "/meta/thread_key",
            "/thread/correlation_id",
            "/content/machine/data/session_id",
            "/content/machine/data/owner_session_id",
        ] {
            if let Some(session_id) =
                Self::normalize_non_empty(payload.pointer(pointer).and_then(|value| value.as_str()))
            {
                return Some(session_id);
            }
        }
        None
    }

    fn extract_record_session_id(msg: &MsgObject) -> Option<String> {
        if let Some(session_id) = Self::normalize_non_empty(msg.thread.correlation_id.as_deref()) {
            return Some(session_id);
        }
        if let Some(session_id) = Self::normalize_non_empty(
            msg.meta
                .get("session_id")
                .and_then(|value| value.as_str())
                .or_else(|| {
                    msg.meta
                        .get("owner_session_id")
                        .and_then(|value| value.as_str())
                }),
        ) {
            return Some(session_id);
        }
        let Ok(payload) = serde_json::to_value(msg) else {
            return None;
        };
        Self::extract_session_id_from_value(&payload)
    }

    /// Local session projection key of one record (`Message Center.md` §5.4):
    /// the sender-declared `to_session` (MsgObject v2) wins, for both the
    /// sender's SENT record and the recipient's records. Group messages are
    /// routed by `to_session` only, defaulting to the group DID. `thread.topic`
    /// is a semantic hint and never a session key. Direct messages without
    /// `to_session` fall back to the legacy session hints, then to the peer
    /// DID, so both directions of a DM land in the same session.
    pub(crate) fn derive_session_id(box_kind: &MailboxKind, msg: &MsgObject) -> Option<String> {
        if Self::is_group_message(msg) {
            if *box_kind == MailboxKind::GroupInbox {
                return msg.to_session.clone();
            }
            return msg.to.first().and_then(|group| {
                crate::group_types::session_key(group, msg.to_session.as_deref()).ok()
            });
        }
        if let Some(session) = Self::normalize_non_empty(msg.to_session.as_deref()) {
            return Some(session);
        }
        if let Some(session_id) = Self::extract_record_session_id(msg) {
            return Some(session_id);
        }
        match box_kind {
            MailboxKind::Sent => msg
                .to
                .first()
                .map(|peer| format!("dm:{}", peer.to_string())),
            _ => Some(format!("dm:{}", msg.from.to_string())),
        }
    }

    pub(crate) async fn load_message(
        &self,
        msg_id: &ObjId,
    ) -> std::result::Result<MsgObject, RPCErrors> {
        if let Some((_, body, _)) = self.groups.object(msg_id).await? {
            return serde_json::from_str(&body.ok_or_else(crate::group_types::missing)?)
                .map_err(|e| RPCErrors::ReasonError(e.to_string()));
        }
        if let Some(msg) = self.with_state_read(|state| Ok(state.messages.get(&msg_id.to_string()).cloned()))? {
            return Ok(msg);
        }
        let msg_id = msg_id.clone();
        let named_store = self.named_store().await?;
        let msg_json = named_store.get_object(&msg_id).await.map_err(|error| {
            RPCErrors::ReasonError(format!(
                "load message {} from named_store failed: {}",
                msg_id.to_string(),
                error
            ))
        })?;

        serde_json::from_str::<MsgObject>(&msg_json).map_err(|error| {
            RPCErrors::ReasonError(format!(
                "parse message {} from named_store failed: {}",
                msg_id.to_string(),
                error
            ))
        })
    }

    fn message_obj_id(msg: &MsgObject) -> ObjId {
        msg.gen_obj_id().0
    }

    pub(crate) fn ensure_message(state: &mut MessageCenterState, msg: MsgObject) -> MsgObject {
        let msg_key = Self::message_obj_id(&msg).to_string();
        if let Some(existing) = state.messages.get(&msg_key) {
            return existing.clone();
        }
        state.messages.insert(msg_key, msg.clone());
        msg
    }

    pub(crate) fn build_record_id(
        owner: &DID,
        box_kind: &MailboxKind,
        msg_id: &ObjId,
        variant: &str,
    ) -> String {
        format!(
            "{}|{}|{}|{}",
            owner.to_string(),
            Self::box_kind_name(box_kind),
            msg_id.to_string(),
            Self::sanitize_token(variant)
        )
    }

    /// Deterministic idempotency key of one delivery:
    /// hash(msg_id + target_did + transport_did).
    pub(crate) fn build_delivery_id(
        msg_id: &ObjId,
        target_did: &DID,
        transport_did: &DID,
    ) -> String {
        let mut hasher = Sha256::new();
        hasher.update(msg_id.to_string().as_bytes());
        hasher.update(b"|");
        hasher.update(target_did.to_string().as_bytes());
        hasher.update(b"|");
        hasher.update(transport_did.to_string().as_bytes());
        format!("dlv-{}", hex::encode(&hasher.finalize()[..16]))
    }

    /// Initial `RecipientState` of an inbound record. A reaction, or the
    /// redaction that cancels one, is a quick interaction folded into its
    /// target by every client: it has no row of its own to be read with, so it
    /// is stored READ and never counts towards a session's `unread_count`.
    pub(crate) fn inbound_initial_state(msg: &MsgObject) -> RecipientState {
        if msg.content.machine.as_ref().and_then(|m| m.intent.as_deref()) == Some("opendan.turn.interrupted") {
            return RecipientState::Read;
        }
        match msg.relates_to.as_ref().map(|relation| &relation.rel) {
            Some(MsgRelType::Reaction | MsgRelType::Redact) => RecipientState::Read,
            _ => RecipientState::Unread,
        }
    }

    pub(crate) fn build_mailbox_record(
        owner: DID,
        box_kind: MailboxKind,
        msg: &MsgObject,
        initial_state: RecipientState,
        ingress: Option<IngressContext>,
        tags: Vec<String>,
        variant: &str,
    ) -> std::result::Result<MailboxRecord, RPCErrors> {
        let msg_id = Self::message_obj_id(msg);
        let record_id = Self::build_record_id(&owner, &box_kind, &msg_id, variant);
        let session_id = Self::derive_session_id(&box_kind, msg);
        let mailbox = MailboxAddress::new(owner.clone(), session_id.clone())
            .map_err(RPCErrors::ParseRequestError)?;
        let now_ms = Self::now_ms();
        let record_to = match box_kind {
            MailboxKind::Inbox | MailboxKind::GroupInbox | MailboxKind::RequestBox => owner.clone(),
            MailboxKind::Sent => msg.to.first().cloned().unwrap_or_else(|| owner.clone()),
        };
        Ok(MailboxRecord {
            mailbox,
            record_id,
            owner,
            box_kind,
            msg_id,
            msg_kind: msg.kind,
            state: initial_state,
            from: msg.from.clone(),
            from_name: None,
            to: record_to,
            session_id,
            // The sender's clock places a record no later than its arrival
            // here: a device whose clock runs ahead would otherwise sort its
            // question after the Agent's answer to it (#874).
            sort_key: match msg.created_at_ms {
                0 => now_ms,
                sent => sent.min(now_ms),
            },
            tags,
            ingress,
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
        })
    }

    async fn load_box_records(
        &self,
        mailbox: &MailboxAddress,
        box_kind: &MailboxKind,
        state_filter: Option<&[RecipientState]>,
        descending: bool,
    ) -> std::result::Result<Vec<MailboxRecord>, RPCErrors> {
        self.msg_box_db
            .list_records(mailbox, box_kind, state_filter, descending)
            .await
    }

    pub(crate) fn filter_after_cursor(
        records: Vec<MailboxRecord>,
        cursor_sort_key: Option<u64>,
        cursor_record_id: Option<&str>,
        descending: bool,
    ) -> Vec<MailboxRecord> {
        let Some(cursor_sort_key) = cursor_sort_key else {
            return records;
        };
        let cursor_record_id = cursor_record_id.unwrap_or("");

        records
            .into_iter()
            .filter(|record| {
                if descending {
                    record.sort_key < cursor_sort_key
                        || (record.sort_key == cursor_sort_key
                            && record.record_id.as_str() < cursor_record_id)
                } else {
                    record.sort_key > cursor_sort_key
                        || (record.sort_key == cursor_sort_key
                            && record.record_id.as_str() > cursor_record_id)
                }
            })
            .collect()
    }

    pub(crate) fn owner_from_record_id(record_id: &str) -> std::result::Result<DID, RPCErrors> {
        let owner = record_id.split('|').next().ok_or_else(|| {
            RPCErrors::ReasonError(format!("invalid record id '{}': missing owner", record_id))
        })?;
        let mailbox = MailboxAddress::try_from(owner.to_string()).map_err(|error| {
            RPCErrors::ParseRequestError(format!("invalid record owner: {error}"))
        })?;
        if mailbox.session_id().is_some() {
            return Err(RPCErrors::ParseRequestError(
                "record owner must be a bare DID".into(),
            ));
        }
        Ok(mailbox.owner().clone())
    }

    pub(crate) async fn build_record_view(
        &self,
        record: MailboxRecord,
        with_object: Option<bool>,
    ) -> std::result::Result<MailboxRecordWithObject, RPCErrors> {
        let mut result = MailboxRecordWithObject { record, msg: None };
        if with_object.unwrap_or(false) {
            if !self
                .groups
                .object(&result.record.msg_id)
                .await?
                .is_some_and(|(_, b, _)| b.is_none())
            {
                result.msg = Some(self.load_message(&result.record.msg_id).await?);
            }
        }
        Ok(result)
    }

    fn next_state_on_take(
        box_kind: &MailboxKind,
        state: &RecipientState,
    ) -> Option<RecipientState> {
        match (box_kind, state) {
            (MailboxKind::Inbox, RecipientState::Unread)
            | (MailboxKind::GroupInbox, RecipientState::Unread)
            | (MailboxKind::RequestBox, RecipientState::Unread) => Some(RecipientState::Reading),
            _ => None,
        }
    }

    fn is_valid_transition(
        box_kind: &MailboxKind,
        current: &RecipientState,
        next: &RecipientState,
    ) -> bool {
        if current == next {
            return true;
        }
        if matches!(next, RecipientState::Deleted | RecipientState::Archived) {
            return true;
        }

        match box_kind {
            MailboxKind::Inbox | MailboxKind::GroupInbox | MailboxKind::RequestBox => match current
            {
                RecipientState::Unread => {
                    matches!(next, RecipientState::Reading | RecipientState::Read)
                }
                RecipientState::Reading => {
                    matches!(next, RecipientState::Unread | RecipientState::Read)
                }
                RecipientState::Read => matches!(next, RecipientState::Reading),
                _ => false,
            },
            // SENT records have no reading semantics: only archive / delete.
            MailboxKind::Sent => false,
        }
    }

    pub(crate) async fn is_contact_blocked(
        &self,
        did: &DID,
        owner: Option<DID>,
    ) -> std::result::Result<bool, RPCErrors> {
        let contact = self.contact_mgr.get_contact(did.clone(), owner).await?;
        Ok(contact
            .map(|item| item.access_level == AccessGroupLevel::Block)
            .unwrap_or(false))
    }

    /// Who an ingress message speaks for, as identified by the transport
    /// (`IngressContext.extra.principal_did`).
    pub(crate) fn ingress_principal(ingress: Option<&IngressContext>) -> Option<DID> {
        ingress?
            .extra
            .as_ref()?
            .get(INGRESS_PRINCIPAL_KEY)?
            .as_str()
            .and_then(|did| DID::from_str(did).ok())
    }

    /// The target's admission policy towards the principal when the
    /// transport identified one, otherwise towards the sender.
    pub(crate) async fn decide_inbox_kind(
        &self,
        sender: &DID,
        principal: Option<&DID>,
        target: &DID,
        context_id: Option<String>,
    ) -> std::result::Result<Option<MailboxKind>, RPCErrors> {
        let subject = principal.unwrap_or(sender);
        let decision: AccessDecision = self
            .contact_mgr
            .check_access_permission(subject.clone(), context_id, Some(target.clone()))
            .await?;
        if decision.allow_delivery {
            return Ok(Some(MailboxKind::Inbox));
        }

        let target_box = decision.target_box.to_ascii_uppercase();
        if target_box == "REQUEST_BOX" {
            Ok(Some(MailboxKind::RequestBox))
        } else {
            Ok(None)
        }
    }

    /// Resolve a *determined* target DID into a delivery envelope.
    ///
    /// `post_send` only accepts confirmed `MsgObject.to`; exactly two
    /// deterministic branches exist (`Message Center.md` §2.2):
    ///
    /// - local shadow endpoint DID (`did:msgtunnel:*`) → MessageTunnel: the
    ///   embedded `tunnel_instance_id` names a registered tunnel; the platform
    ///   address comes from the DID's embedded account, snapshot into the
    ///   envelope.
    /// - shareable DID (everything else) → MessageHub native delivery.
    ///
    /// Any resolution failure fails the whole `post_send`. There is no default
    /// tunnel, no default chat and no last-active fallback.
    pub(crate) fn build_delivery_envelope(
        &self,
        msg_id: &ObjId,
        target_did: DID,
    ) -> std::result::Result<DeliveryEnvelope, String> {
        if let Some((account_id, account_type, tunnel_instance_id)) =
            ContactMgr::parse_msgtunnel_did(&target_did)
        {
            let route = self
                .lookup_tunnel_route(&tunnel_instance_id)
                .ok_or_else(|| {
                    format!(
                    "unknown tunnel_instance_id '{}' for endpoint target {}; no tunnel registered",
                    tunnel_instance_id,
                    target_did.to_string()
                )
                })?;

            // The DID-embedded account is the delivery address. `chat_id` for
            // conversational platforms, `address` for mailbox-style platforms;
            // the executor consumes the snapshot and never guesses.
            let (chat_id, address) = if account_type == "addr" {
                (None, Some(account_id.clone()))
            } else {
                (Some(account_id.clone()), None)
            };
            let snapshot = DeliverySnapshot {
                platform: Some(route.platform.clone()),
                account_id: Some(account_id),
                account_type: Some(account_type),
                chat_id,
                address,
                ext_ids: HashMap::new(),
                extra: None,
            };
            return Ok(DeliveryEnvelope {
                msg_id: msg_id.clone(),
                target_did,
                transport_did: route.transport_did,
                transport: TransportKind::Tunnel {
                    platform: route.platform,
                    tunnel_instance_id,
                },
                address: Some(snapshot),
            });
        }

        if self.is_account_without_inbox(&target_did) {
            return Err(format!(
                "recipient-has-no-inbox: {} has no personal inbox in this Zone; message it in a group session",
                target_did.to_string()
            ));
        }
        // Shareable DID → MessageHub native delivery.
        let hub_did = self.message_hub_did().ok_or_else(|| {
            format!(
                "no message hub executor available for shareable target {}",
                target_did.to_string()
            )
        })?;
        let route = self
            .cyfs_dispatch
            .read()
            .unwrap()
            .outgoing
            .get(&target_did.to_string())
            .cloned();
        let address = route.map(|route| DeliverySnapshot {
            platform: Some("cyfs".into()),
            account_id: None,
            account_type: None,
            chat_id: None,
            address: Some(route.target),
            ext_ids: HashMap::new(),
            extra: None,
        });
        Ok(DeliveryEnvelope {
            msg_id: msg_id.clone(),
            target_did,
            transport_did: hub_did,
            transport: TransportKind::Native,
            address,
        })
    }

    /// CYFS dispatch receive. `jwt` is the verified JWT original when the
    /// message arrived in signed form; it is kept next to the canonical JSON.
    pub(crate) async fn dispatch_to_receiver(
        &self,
        msg: MsgObject,
        jwt: Option<String>,
        receiver: DID,
        target: String,
    ) -> std::result::Result<DispatchResult, RPCErrors> {
        if !self.is_local_recipient(&receiver)
            || !msg.to.contains(&receiver)
            || (Self::is_group_message(&msg) && Self::group_did_from_message(&msg)? != receiver)
        {
            return Err(RPCErrors::NoPermission(
                "not a local message receiver".into(),
            ));
        }
        if self.groups.load(&receiver).await?.is_some() && !Self::is_group_message(&msg) {
            return Err(RPCErrors::ParseRequestError(
                "hosted-group-requires-group-msg".into(),
            ));
        }
        if Self::is_group_message(&msg) {
            return self
                .accept_group_message(
                    &crate::group_types::GroupActor {
                        did: msg.from.clone(),
                        client: None,
                        remote: true,
                    },
                    msg,
                    jwt,
                )
                .await;
        }
        let msg_id = msg.gen_obj_id().0;
        if let Some(jwt) = jwt.as_deref() {
            Self::validate_ingress_message(&msg)?;
            self.msg_box_db
                .put_msg_jwt(&msg_id, jwt, Self::now_ms())
                .await?;
        }
        self.dispatch_internal(
            msg,
            None,
            Some(msg_id.to_string()),
            Some((receiver, target)),
        )
        .await
    }

    pub(crate) async fn query_cyfs_dispatch(
        &self,
        principal: &str,
        target: &str,
        obj_id: &ObjId,
    ) -> std::result::Result<Option<DispatchResult>, RPCErrors> {
        self.load_dispatch_idempotency(
            &format!("cyfs:{}:{}", principal, target),
            &obj_id.to_string(),
        )
        .await
    }

    async fn dispatch_internal(
        &self,
        msg: MsgObject,
        ingress_ctx: Option<IngressContext>,
        idempotency_key: Option<String>,
        receiver: Option<(DID, String)>,
    ) -> std::result::Result<DispatchResult, RPCErrors> {
        Self::validate_ingress_message(&msg)?;
        if Self::is_group_message(&msg) {
            let actor = crate::group_types::GroupActor {
                did: msg.from.clone(),
                client: None,
                remote: receiver.is_some(),
            };
            return self.accept_group_message(&actor, msg, None).await;
        }
        let idempotency_owner_scope = match &receiver {
            Some((_, target)) => format!("cyfs:{}:{}", msg.from.to_string(), target),
            None => Self::dispatch_idempotency_owner_scope(&msg, ingress_ctx.as_ref()),
        };
        if let Some(key) = idempotency_key.as_ref() {
            if let Some(cached) = self
                .load_dispatch_idempotency(&idempotency_owner_scope, key)
                .await?
            {
                return Ok(cached);
            }
        }

        enum DispatchPrepare {
            Ready {
                stored_msg: MsgObject,
                stored_msg_id: ObjId,
                stored_msg_json: String,
                sender: DID,
                context_id: Option<String>,
                ingress: Option<IngressContext>,
            },
        }

        let prepared = self.with_state_write(|state| {
            let stored_msg = Self::ensure_message(state, msg);
            let (stored_msg_id, stored_msg_json) = stored_msg.gen_obj_id();

            let sender = stored_msg.from.clone();
            let context_id = ingress_ctx.as_ref().and_then(|ctx| ctx.context_id.clone());

            Ok(DispatchPrepare::Ready {
                stored_msg,
                stored_msg_id,
                stored_msg_json,
                sender,
                context_id,
                ingress: Self::ingress_snapshot(ingress_ctx.as_ref()),
            })
        })?;

        let (stored_msg, stored_msg_id, stored_msg_json, sender, context_id, ingress) =
            match prepared {
                DispatchPrepare::Ready {
                    stored_msg,
                    stored_msg_id,
                    stored_msg_json,
                    sender,
                    context_id,
                    ingress,
                } => (
                    stored_msg,
                    stored_msg_id,
                    stored_msg_json,
                    sender,
                    context_id,
                    ingress,
                ),
            };
        let retention_key = Self::dispatch_idempotency_retention_key(&stored_msg, ingress.as_ref());
        let principal = Self::ingress_principal(ingress.as_ref());

        let mut result = DispatchResult {
            ok: true,
            msg_id: stored_msg_id.clone(),
            delivered_recipients: Vec::new(),
            dropped_recipients: Vec::new(),
            delivered_group: None,
            delivered_agents: Vec::new(),
            reason: None,
        };
        let mut mailbox_records = Vec::<MailboxRecord>::new();
        let mut rejected_edit = None;

        {
            let recipients = match &receiver {
                Some((recipient, _)) => vec![recipient.clone()],
                None => Self::dedupe_dids(stored_msg.to.clone()),
            };
            if recipients.is_empty() {
                warn!(
                    "dispatch has no recipients, cannot write inbox: msg_id={}, sender={}, context_id={}",
                    stored_msg_id.to_string(),
                    sender.to_string(),
                    context_id.as_deref().unwrap_or("-"),
                );
            }
            for recipient in recipients {
                if self.lacks_personal_inbox(&recipient).await {
                    warn!(
                        "dispatch dropped a recipient without a personal inbox: msg_id={}, recipient={}",
                        stored_msg_id.to_string(),
                        recipient.to_string(),
                    );
                    result.dropped_recipients.push(recipient);
                    continue;
                }
                if self
                    .is_contact_blocked(&sender, Some(recipient.clone()))
                    .await?
                {
                    warn!(
                        "dispatch blocked by sender access policy: msg_id={}, sender={}, recipient={}, context_id={}",
                        stored_msg_id.to_string(),
                        sender.to_string(),
                        recipient.to_string(),
                        context_id.as_deref().unwrap_or("-"),
                    );
                    result.dropped_recipients.push(recipient);
                    continue;
                }
                if let Some(relation) = stored_msg
                    .relates_to
                    .as_ref()
                    .filter(|relation| relation.rel == MsgRelType::Edit)
                {
                    if let Err(error) = self
                        .validate_private_edit(&stored_msg, &relation.target, &recipient)
                        .await
                    {
                        warn!(
                            "dispatch rejected private edit: msg_id={}, sender={}, recipient={}, target={}, error={}",
                            stored_msg_id.to_string(),
                            sender.to_string(),
                            recipient.to_string(),
                            relation.target.to_string(),
                            error,
                        );
                        result.dropped_recipients.push(recipient);
                        rejected_edit = Some(error);
                        continue;
                    }
                }

                if crate::friend_service::is_friend_message(&stored_msg) {
                    let ingress = match crate::friend_service::friend_data(&stored_msg) {
                        Some(data) => {
                            self.accept_friend_message(&recipient, &stored_msg, data)
                                .await?
                        }
                        None => crate::friend_service::FriendIngress::Drop,
                    };
                    match ingress {
                        crate::friend_service::FriendIngress::Drop => {
                            result.dropped_recipients.push(recipient);
                            continue;
                        }
                        crate::friend_service::FriendIngress::Control => {
                            result.delivered_recipients.push(recipient);
                            continue;
                        }
                        crate::friend_service::FriendIngress::Mailbox => {}
                    }
                }

                let from_group = self.is_notice_of_own_group(&stored_msg, &recipient).await;
                let decided = if from_group {
                    Ok(Some(MailboxKind::Inbox))
                } else {
                    self.decide_inbox_kind(&sender, principal.as_ref(), &recipient, context_id.clone())
                        .await
                };
                let decision = match decided {
                    Ok(value) => value,
                    Err(error) => {
                        warn!(
                            "dispatch failed while deciding inbox: msg_id={}, sender={}, recipient={}, context_id={}, error={}",
                            stored_msg_id.to_string(),
                            sender.to_string(),
                            recipient.to_string(),
                            context_id.as_deref().unwrap_or("-"),
                            error,
                        );
                        return Err(error);
                    }
                };
                match decision {
                    Some(box_kind) => {
                        if box_kind == MailboxKind::RequestBox {
                            warn!(
                                "dispatch inbox not found, route to REQUEST_BOX: msg_id={}, sender={}, recipient={}, context_id={}",
                                stored_msg_id.to_string(),
                                sender.to_string(),
                                recipient.to_string(),
                                context_id.as_deref().unwrap_or("-"),
                            );
                        }
                        mailbox_records.push(Self::build_mailbox_record(
                            recipient.clone(),
                            box_kind,
                            &stored_msg,
                            if crate::friend_service::is_friend_message(&stored_msg) && self.zone_account_user_id(&recipient).is_some() {
                                RecipientState::Read
                            } else {
                                Self::inbound_initial_state(&stored_msg)
                            },
                            ingress.clone(),
                            if from_group {
                                vec![format!("group:{}", sender.to_string())]
                            } else {
                                Vec::new()
                            },
                            "inbox",
                        )?);
                        result.delivered_recipients.push(recipient);
                    }
                    None => {
                        warn!(
                            "dispatch inbox not found, dropping recipient: msg_id={}, sender={}, recipient={}, context_id={}",
                            stored_msg_id.to_string(),
                            sender.to_string(),
                            recipient.to_string(),
                            context_id.as_deref().unwrap_or("-"),
                        );
                        result.dropped_recipients.push(recipient);
                    }
                }
            }
        }

        if result.delivered_recipients.is_empty() {
            if let Some(error) = rejected_edit {
                return Err(error);
            }
        }

        if !mailbox_records.is_empty() {
            let arrival = if receiver.is_some() {
                crate::buckets::Arrival::Remote
            } else {
                crate::buckets::Arrival::Local
            };
            self.store_message(&stored_msg_id, &stored_msg_json, &stored_msg, arrival)
                .await?;
        }
        let now_ms = Self::now_ms();
        let expires_at_ms = if receiver.is_some() {
            None
        } else {
            Self::idempotency_expires_at(now_ms)
        };
        match self
            .msg_box_db
            .commit_dispatch_records(
                IDEMPOTENCY_SCOPE_DISPATCH,
                &idempotency_owner_scope,
                idempotency_key.as_deref(),
                Some(retention_key.as_str()),
                &stored_msg_id,
                &stored_msg,
                &mailbox_records,
                &result,
                now_ms,
                expires_at_ms,
            )
            .await?
        {
            IdempotencyCommitOutcome::Reused(cached) => return Ok(cached),
            IdempotencyCommitOutcome::Committed => {
                self.note_records_committed(&mailbox_records).await;
                if receiver.is_some() {
                    for record in mailbox_records.iter() {
                        self.note_received_group_invitation(&record.owner, &stored_msg)
                            .await;
                    }
                }
                for record in mailbox_records.iter() {
                    if let Some(data) = crate::friend_service::friend_data(&stored_msg).filter(|d| d.action == buckyos_api::FRIEND_ACTION_REQUEST) {
                        self.friend_notice(&record.owner, &record.from, &data.request_id, Some(record)).await;
                    }
                    Self::publish_box_changed_event(record, "upsert");
                }
                if crate::friend_service::friend_data(&stored_msg).is_some_and(|d| {
                    (d.action == buckyos_api::FRIEND_ACTION_REQUEST || d.action == buckyos_api::FRIEND_ACTION_ACCEPT)
                        && d.profile_hint.as_ref().and_then(|h| h.avatar.as_ref()).is_none()
                }) {
                    for recipient in result.delivered_recipients.iter() {
                        self.spawn_follow_published_profile(recipient, &stored_msg.from);
                    }
                }
            }
        }
        Ok(result)
    }

    /// Route planning of `post_send`: one delivery envelope per deduped
    /// `msg.to` target. Pure, no writes; one unroutable target fails the plan.
    async fn plan_delivery_envelopes(
        &self,
        msg: &MsgObject,
        msg_id: &ObjId,
    ) -> std::result::Result<Vec<DeliveryEnvelope>, String> {
        let targets = Self::dedupe_dids(msg.to.clone());
        let mut envelopes = Vec::with_capacity(targets.len());
        for target in targets {
            let mut envelope = self.build_delivery_envelope(msg_id, target.clone())?;
            if msg.kind == MsgObjKind::GroupMsg {
                let route = self.native_message_route(msg, &target).await
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| "joined-group-route-not-configured".to_string())?;
                let snapshot = envelope.address.get_or_insert_with(Default::default);
                snapshot.platform = Some("cyfs".into());
                snapshot.address = Some(route.target);
            }
            envelopes.push(envelope);
        }
        Ok(envelopes)
    }

    async fn get_edit_capability_internal(
        &self,
        msg: MsgObject,
    ) -> std::result::Result<MsgEditCapability, RPCErrors> {
        if msg.to.is_empty() {
            return Err(RPCErrors::ParseRequestError(
                "get_edit_capability requires at least one target in msg.to".to_string(),
            ));
        }
        Self::validate_ingress_message(&msg)?;
        let not_editable = |reason: String| MsgEditCapability {
            editable: false,
            reason: Some(reason),
            ..Default::default()
        };

        if Self::is_group_message(&msg) {
            let hosted = match msg.to.as_slice() {
                [group] => self.groups.load(group).await?,
                _ => None,
            };
            // The rules of a group hosted elsewhere are not known here.
            let Some(group) = hosted else {
                return Ok(not_editable("unknown".to_string()));
            };
            let edit_window_ms = group.rules(msg.to_session.as_deref())?.edit.edit_window_ms;
            return Ok(MsgEditCapability {
                editable: edit_window_ms.is_none(),
                reason: edit_window_ms.map(|_| "group edit window".to_string()),
                edit_window_ms,
                text_only: false,
            });
        }

        let msg_id = msg.gen_obj_id().0;
        let envelopes = match self.plan_delivery_envelopes(&msg, &msg_id).await {
            Ok(envelopes) => envelopes,
            Err(reason) => return Ok(not_editable(reason)),
        };
        let mut capability = MsgEditCapability {
            editable: true,
            ..Default::default()
        };
        for envelope in envelopes {
            let declared = self
                .edit_capabilities
                .read()
                .unwrap()
                .get(&envelope.transport_did.to_string())
                .cloned();
            let reason = match declared {
                Some(declared) if declared.supported => {
                    capability.text_only |= declared.text_only;
                    capability.edit_window_ms =
                        match (capability.edit_window_ms, declared.edit_window_ms) {
                            (Some(left), Some(right)) => Some(left.min(right)),
                            (left, right) => left.or(right),
                        };
                    continue;
                }
                Some(_) => match &envelope.transport {
                    TransportKind::Native => "native unsupported".to_string(),
                    TransportKind::Tunnel { platform, .. } => {
                        format!("tunnel:{} unsupported", platform)
                    }
                },
                None => "unknown".to_string(),
            };
            capability.editable = false;
            capability.reason.get_or_insert(reason);
        }
        Ok(capability)
    }

    /// Receive-side rule for a private (non-group) edit, mirroring the group
    /// rule in `accept_group_message_tx`: the original is a plain message the
    /// same author sent into the same conversation of `recipient`, and that
    /// author has not redacted it since.
    async fn validate_private_edit(
        &self,
        edit: &MsgObject,
        target: &ObjId,
        recipient: &DID,
    ) -> std::result::Result<(), RPCErrors> {
        use crate::group_types::{denied, missing};

        let session_id = Self::derive_session_id(&MailboxKind::Inbox, edit);
        let original_record = self
            .msg_box_db
            .list_message_records(target)
            .await?
            .into_iter()
            .find(|record| {
                record.owner == *recipient
                    && matches!(
                        record.box_kind,
                        MailboxKind::Inbox | MailboxKind::RequestBox
                    )
            })
            .ok_or_else(missing)?;
        let original = self
            .get_message_internal(target.clone())
            .await?
            .ok_or_else(missing)?;
        if original.to_session != edit.to_session {
            return Err(missing());
        }
        if original.from != edit.from || original.kind != edit.kind || original.relates_to.is_some()
        {
            return Err(denied("edit-not-allowed"));
        }

        let Some(session_id) = session_id.as_deref() else {
            return Ok(());
        };
        let mut cursor = (original_record.sort_key, original_record.record_id.clone());
        loop {
            let page = self
                .msg_box_db
                .list_session_records(
                    recipient,
                    session_id,
                    PRIVATE_EDIT_REDACT_SCAN_PAGE,
                    Some(cursor.0),
                    Some(cursor.1.as_str()),
                    false,
                )
                .await?;
            let Some(last) = page.last() else {
                return Ok(());
            };
            cursor = (last.sort_key, last.record_id.clone());
            for record in page.iter().filter(|record| record.from == edit.from) {
                let redacts = self
                    .get_message_internal(record.msg_id.clone())
                    .await?
                    .and_then(|msg| msg.relates_to)
                    .is_some_and(|rel| rel.rel == MsgRelType::Redact && rel.target == *target);
                if redacts {
                    return Err(missing());
                }
            }
        }
    }

    pub(crate) async fn post_send_internal(
        &self,
        msg: MsgObject,
        idempotency_key: Option<String>,
    ) -> std::result::Result<PostSendResult, RPCErrors> {
        self.post_send_inner(msg, idempotency_key, None, true).await
    }

    pub(crate) async fn post_send_inner(
        &self,
        msg: MsgObject,
        idempotency_key: Option<String>,
        app: Option<&AppSubmission>,
        keep_sent: bool,
    ) -> std::result::Result<PostSendResult, RPCErrors> {
        if msg.to.is_empty() {
            return Err(RPCErrors::ParseRequestError(
                "post_send requires at least one target in msg.to".to_string(),
            ));
        }
        Self::validate_ingress_message(&msg)?;

        let idempotency_owner_scope = Self::post_send_idempotency_owner_scope(&msg)?;

        if let Some(key) = idempotency_key.as_ref() {
            if let Some(cached) = self
                .load_post_send_idempotency(&idempotency_owner_scope, key)
                .await?
            {
                return Ok(cached);
            }
        }

        enum PostSendPrepare {
            Ready {
                stored_msg: MsgObject,
                stored_msg_id: ObjId,
                stored_msg_json: String,
                author: DID,
                contact_mgr_owner: Option<DID>,
            },
        }

        let prepared = self.with_state_write(|state| {
            let stored_msg = Self::ensure_message(state, msg);
            let (stored_msg_id, stored_msg_json) = stored_msg.gen_obj_id();
            let author = stored_msg.from.clone();
            // Owner scope for contact-manager lookups is the message author.
            let contact_mgr_owner = Some(author.clone());

            Ok(PostSendPrepare::Ready {
                stored_msg,
                stored_msg_id,
                stored_msg_json,
                author,
                contact_mgr_owner,
            })
        })?;

        let (stored_msg, stored_msg_id, stored_msg_json, author, contact_mgr_owner) = match prepared
        {
            PostSendPrepare::Ready {
                stored_msg,
                stored_msg_id,
                stored_msg_json,
                author,
                contact_mgr_owner,
            } => (
                stored_msg,
                stored_msg_id,
                stored_msg_json,
                author,
                contact_mgr_owner,
            ),
        };
        let retention_key = Self::post_send_idempotency_retention_key(&stored_msg);

        if self
            .is_contact_blocked(&author, contact_mgr_owner.clone())
            .await?
        {
            let result = PostSendResult {
                ok: false,
                msg_id: stored_msg_id.clone(),
                deliveries: Vec::new(),
                reason: Some("blocked_author".to_string()),
            };
            let now_ms = Self::now_ms();
            let expires_at_ms = Self::idempotency_expires_at(now_ms);
            match self
                .msg_box_db
                .commit_post_send_records(
                    IDEMPOTENCY_SCOPE_POST_SEND,
                    &idempotency_owner_scope,
                    idempotency_key.as_deref(),
                    Some(retention_key.as_str()),
                    &stored_msg_id,
                    &stored_msg,
                    None,
                    &[],
                    &result,
                    now_ms,
                    expires_at_ms,
                )
                .await?
            {
                IdempotencyCommitOutcome::Reused(cached) => return Ok(cached),
                IdempotencyCommitOutcome::Committed => {}
            }
            return Ok(result);
        }

        // Phase 1: resolve every target up front (pure, no writes). One
        // unroutable target fails the whole post_send with a clear reason —
        // the database keeps no partial state, never a silent fallback.
        let envelopes = match self.plan_delivery_envelopes(&stored_msg, &stored_msg_id).await {
            Ok(envelopes) => envelopes,
            Err(reason) => {
                let result = PostSendResult {
                    ok: false,
                    msg_id: stored_msg_id.clone(),
                    deliveries: Vec::new(),
                    reason: Some(reason),
                };
                let now_ms = Self::now_ms();
                let expires_at_ms = Self::idempotency_expires_at(now_ms);
                match self
                    .msg_box_db
                    .commit_post_send_records(
                        IDEMPOTENCY_SCOPE_POST_SEND,
                        &idempotency_owner_scope,
                        idempotency_key.as_deref(),
                        Some(retention_key.as_str()),
                        &stored_msg_id,
                        &stored_msg,
                        None,
                        &[],
                        &result,
                        now_ms,
                        expires_at_ms,
                    )
                    .await?
                {
                    IdempotencyCommitOutcome::Reused(cached) => return Ok(cached),
                    IdempotencyCommitOutcome::Committed => {}
                }
                return Ok(result);
            }
        };

        // Phase 2: persist the message, the SENT mailbox record and one
        // delivery record per target. All ids are deterministic, so replays
        // converge onto the same rows.
        self.store_message(
            &stored_msg_id,
            &stored_msg_json,
            &stored_msg,
            crate::buckets::Arrival::Local,
        )
        .await?;

        if let Some(key) = idempotency_key.as_ref() {
            if let Some(cached) = self
                .load_post_send_idempotency(&idempotency_owner_scope, key)
                .await?
            {
                return Ok(cached);
            }
        }

        let mut sent_record = Self::build_mailbox_record(
            author.clone(),
            MailboxKind::Sent,
            &stored_msg,
            RecipientState::Read,
            None,
            Vec::new(),
            "owner-sent",
        )?;
        // The author's own Zone orders what they send by when it arrived: a
        // device clock behind this node would put a question above the
        // answer it follows (#874). `created_at_ms` stays the device's.
        sent_record.sort_key = sent_record.created_at_ms;

        let now_ms = Self::now_ms();
        let mut delivery_records = Vec::with_capacity(envelopes.len());
        let mut deliveries = Vec::with_capacity(envelopes.len());
        for envelope in envelopes {
            let delivery_id = Self::build_delivery_id(
                &envelope.msg_id,
                &envelope.target_did,
                &envelope.transport_did,
            );
            let record = DeliveryRecord {
                delivery_id: delivery_id.clone(),
                envelope: envelope.clone(),
                state: DeliveryState::Wait,
                attempts: 0,
                next_retry_at_ms: None,
                external_msg_id: None,
                delivered_at_ms: None,
                last_error: None,
                created_at_ms: now_ms,
                updated_at_ms: now_ms,
            };
            deliveries.push(PostSendDelivery {
                delivery_id: delivery_id.clone(),
                transport_did: envelope.transport_did,
                target_did: envelope.target_did,
                transport: envelope.transport,
            });
            delivery_records.push(record);
        }

        let result = PostSendResult {
            ok: true,
            msg_id: stored_msg_id.clone(),
            deliveries,
            reason: None,
        };
        let expires_at_ms = Self::idempotency_expires_at(now_ms);
        let (scope, key, stored) = match app {
            Some(submission) => (
                APP_SEND_SCOPE,
                Some(submission.key.as_str()),
                AppAdmission::App {
                    digest: submission.digest.clone(),
                    post: result.clone(),
                },
            ),
            None => (
                IDEMPOTENCY_SCOPE_POST_SEND,
                idempotency_key.as_deref(),
                AppAdmission::Plain(result.clone()),
            ),
        };
        match self
            .msg_box_db
            .commit_post_send_records(
                scope,
                &idempotency_owner_scope,
                key,
                Some(retention_key.as_str()),
                &stored_msg_id,
                &stored_msg,
                keep_sent.then_some(&sent_record),
                &delivery_records,
                &stored,
                now_ms,
                expires_at_ms,
            )
            .await?
        {
            IdempotencyCommitOutcome::Reused(cached) => {
                let accepted = cached.replay(app)?;
                if app.is_some() && accepted.msg_id != stored_msg_id {
                    if let Err(error) = self.discard_app_attempt(&stored_msg_id, &stored_msg).await {
                        warn!("discard duplicate app message {}: {}", stored_msg_id.to_string(), error);
                    }
                }
                return Ok(accepted);
            }
            IdempotencyCommitOutcome::Committed => {
                if keep_sent {
                    self.note_records_committed(std::slice::from_ref(&sent_record))
                        .await;
                    Self::publish_box_changed_event(&sent_record, "upsert");
                }
                for record in delivery_records.iter() {
                    Self::publish_delivery_changed_event(record, "enqueue");
                }
            }
        }
        Ok(result)
    }

    async fn get_next_internal(
        &self,
        mailbox: MailboxAddress,
        box_kind: MailboxKind,
        state_filter: Option<Vec<RecipientState>>,
        lock_on_take: Option<bool>,
        with_object: Option<bool>,
    ) -> std::result::Result<Option<MailboxRecordWithObject>, RPCErrors> {
        let default_filter = match box_kind {
            MailboxKind::Inbox | MailboxKind::GroupInbox | MailboxKind::RequestBox => {
                Some(vec![RecipientState::Unread])
            }
            MailboxKind::Sent => None,
        };
        let effective_filter = state_filter.or(default_filter);
        let state_filter_ref = effective_filter.as_deref();
        let records = self
            .load_box_records(&mailbox, &box_kind, state_filter_ref, false)
            .await?;
        let mut selected = None;
        for mut record in records {
            if lock_on_take.unwrap_or(true) {
                if let Some(next_state) = Self::next_state_on_take(&box_kind, &record.state) {
                    let before = record.clone();
                    record.state = next_state;
                    record.updated_at_ms = Self::now_ms().max(before.updated_at_ms + 1);
                    if !self
                        .msg_box_db
                        .compare_update_record(&before, &record)
                        .await?
                    {
                        continue;
                    }
                    Self::publish_box_changed_event(&record, "take");
                }
            }
            selected = Some(record);
            break;
        }
        let Some(record) = selected else {
            return Ok(None);
        };
        let record = self.build_record_view(record, with_object).await?;
        Ok(Some(record))
    }

    async fn get_next_delivery_internal(
        &self,
        transport_did: DID,
        lock_on_take: Option<bool>,
        with_object: Option<bool>,
    ) -> std::result::Result<Option<DeliveryRecordWithObject>, RPCErrors> {
        let now_ms = Self::now_ms();
        // Lease sweep first: reclaim SENDING rows from crashed executors so a
        // lost notification never strands a delivery (the poll IS the sweep).
        let lease_deadline = now_ms.saturating_sub(DELIVERY_SENDING_LEASE_MS);
        let reclaimed = self
            .msg_box_db
            .reclaim_stale_sending(&transport_did, lease_deadline, now_ms)
            .await?;
        if reclaimed > 0 {
            warn!(
                "reclaimed {} stale SENDING delivery record(s) for {}",
                reclaimed,
                transport_did.to_string()
            );
        }

        let taken = self
            .msg_box_db
            .take_next_delivery(&transport_did, now_ms, lock_on_take.unwrap_or(true))
            .await?;
        let Some(record) = taken else {
            return Ok(None);
        };
        Self::publish_delivery_changed_event(&record, "take");

        let mut view = DeliveryRecordWithObject { record, msg: None };
        if with_object.unwrap_or(false) {
            view.msg = Some(self.load_message(&view.record.envelope.msg_id).await?);
        }
        Ok(Some(view))
    }

    fn retry_backoff_ms(attempts: u32) -> u64 {
        let shift = attempts.min(16);
        (DELIVERY_RETRY_BASE_MS.saturating_mul(1u64 << shift)).min(DELIVERY_RETRY_MAX_MS)
    }

    async fn report_delivery_internal(
        &self,
        delivery_id: String,
        result_payload: DeliveryReportResult,
    ) -> std::result::Result<DeliveryRecord, RPCErrors> {
        let mut record = self
            .msg_box_db
            .get_delivery(&delivery_id)
            .await?
            .ok_or_else(|| {
                RPCErrors::ReasonError(format!("delivery record {} not found", delivery_id))
            })?;

        if record.state == DeliveryState::Sent {
            return Ok(record);
        }
        let now_ms = Self::now_ms();
        record.attempts = record.attempts.saturating_add(1);

        if result_payload.ok {
            record.state = DeliveryState::Sent;
            record.external_msg_id = result_payload.external_msg_id.clone();
            record.delivered_at_ms = Some(result_payload.delivered_at_ms.unwrap_or(now_ms));
            record.next_retry_at_ms = None;
            record.last_error = None;
        } else {
            let retryable = result_payload.retryable.unwrap_or(true);
            let error = DeliveryError {
                error_code: result_payload.error_code.clone(),
                message: result_payload
                    .error_message
                    .clone()
                    .unwrap_or_else(|| "delivery failed".to_string()),
                retryable,
                duplicate_risk: false,
            };
            record.last_error = Some(error);
            let too_many_attempts = record.attempts >= MAX_DELIVERY_RETRY;
            if retryable && !too_many_attempts {
                // FAILED → WAIT with backoff: the retry scheduler is the queue
                // itself (next_retry_at_ms gates take_next_delivery).
                record.state = DeliveryState::Wait;
                let backoff = result_payload
                    .retry_after_ms
                    .unwrap_or_else(|| Self::retry_backoff_ms(record.attempts));
                record.next_retry_at_ms = Some(now_ms.saturating_add(backoff));
            } else {
                record.state = DeliveryState::Dead;
                record.next_retry_at_ms = None;
            }
        }

        record.updated_at_ms = now_ms;
        self.msg_box_db.upsert_delivery(&record).await?;
        let record = self
            .msg_box_db
            .get_delivery(&delivery_id)
            .await?
            .unwrap_or(record);
        Self::publish_delivery_changed_event(&record, "delivery");
        self.publish_sent_delivery_changed(&record.envelope.msg_id)
            .await;
        Ok(record)
    }

    /// Delivery progress is aggregated into the sender's SENT timeline at read
    /// time and never changes the SENT record itself, so the record is
    /// announced as changed for the sender's own subscribers (MessageHub
    /// refreshes its delivery state from that event).
    pub(crate) async fn publish_sent_delivery_changed(&self, msg_id: &ObjId) {
        match self.msg_box_db.list_message_records(msg_id).await {
            Ok(records) => {
                for record in records
                    .iter()
                    .filter(|record| record.box_kind == MailboxKind::Sent)
                {
                    Self::publish_box_changed_event(record, "delivery");
                }
            }
            Err(error) => warn!(
                "msg_center cannot announce delivery of {}: {:?}",
                msg_id.to_string(),
                error
            ),
        }
    }

    pub(crate) async fn update_record_state_internal(
        &self,
        mut record: MailboxRecord,
        new_state: RecipientState,
    ) -> std::result::Result<MailboxRecord, RPCErrors> {
        let before = record.clone();

        if !Self::is_valid_transition(&record.box_kind, &record.state, &new_state) {
            return Err(RPCErrors::ReasonError(format!(
                "invalid state transition {:?} -> {:?} for {:?}",
                record.state, new_state, record.box_kind
            )));
        }

        record.state = new_state;
        record.updated_at_ms = Self::now_ms().max(before.updated_at_ms + 1);
        if !self
            .msg_box_db
            .compare_update_record(&before, &record)
            .await?
        {
            return Err(RPCErrors::ReasonError(
                "mailbox record changed; retry".into(),
            ));
        }
        if record.state == RecipientState::Read {
            self.advance_group_read_from_record(&record).await?;
        }
        Self::publish_box_changed_event(&record, "state");
        Ok(record)
    }

    async fn update_record_session_internal(
        &self,
        mut record: MailboxRecord,
        session_id: String,
    ) -> std::result::Result<MailboxRecord, RPCErrors> {
        let session_id = session_id.trim();
        if session_id.is_empty() {
            return Err(RPCErrors::ReasonError(
                "session_id cannot be empty".to_string(),
            ));
        }

        let before = record.clone();

        if record.session_id.as_deref() == Some(session_id) {
            return Ok(record);
        }

        record.session_id = Some(session_id.to_string());
        record.mailbox = MailboxAddress::new(record.owner.clone(), record.session_id.clone())
            .map_err(RPCErrors::ParseRequestError)?;
        record.updated_at_ms = Self::now_ms().max(before.updated_at_ms + 1);
        if !self
            .msg_box_db
            .compare_update_record(&before, &record)
            .await?
        {
            return Err(RPCErrors::ReasonError(
                "mailbox record changed; retry".into(),
            ));
        }
        Self::publish_box_changed_event(&before, "move_out");
        Self::publish_box_changed_event(&record, "move_in");
        Ok(record)
    }

    /// Aggregate all delivery records of one outbound message into the session
    /// view (`Message Center.md` §5.3): all SENT → delivered; any WAIT/SENDING
    /// → sending; some DEAD/FAILED → partial_failed; all DEAD → failed.
    fn aggregate_delivery_view(deliveries: &[DeliveryRecord]) -> Option<SessionDeliveryView> {
        if deliveries.is_empty() {
            return None;
        }
        let mut pending = 0usize;
        let mut sent = 0usize;
        let mut dead_or_failed = 0usize;
        let mut per_target = Vec::with_capacity(deliveries.len());
        for record in deliveries {
            match record.state {
                DeliveryState::Wait | DeliveryState::Sending => pending += 1,
                DeliveryState::Sent => sent += 1,
                DeliveryState::Failed | DeliveryState::Dead => dead_or_failed += 1,
            }
            per_target.push(SessionDeliveryTarget {
                target_did: record.envelope.target_did.clone(),
                state: record.state,
                attempts: record.attempts,
                external_msg_id: record.external_msg_id.clone(),
                last_error: record.last_error.clone(),
            });
        }

        let overall = if pending > 0 {
            SessionDeliveryOverall::Sending
        } else if dead_or_failed == 0 {
            SessionDeliveryOverall::Delivered
        } else if sent > 0 {
            SessionDeliveryOverall::PartialFailed
        } else {
            SessionDeliveryOverall::Failed
        };

        Some(SessionDeliveryView {
            overall,
            per_target,
        })
    }

    pub(crate) async fn build_session_item(
        &self,
        record: MailboxRecord,
        with_object: bool,
    ) -> std::result::Result<SessionMessageItem, RPCErrors> {
        let direction = match record.box_kind {
            MailboxKind::Sent => SessionMessageDirection::Out,
            _ => SessionMessageDirection::In,
        };
        let (recipient_state, delivery) = match direction {
            SessionMessageDirection::In => (Some(record.state), None),
            SessionMessageDirection::Out => {
                let deliveries = self
                    .msg_box_db
                    .list_deliveries_for_msg(&record.msg_id)
                    .await?;
                (None, Self::aggregate_delivery_view(&deliveries))
            }
        };
        let msg = if with_object
            && !self
                .groups
                .object(&record.msg_id)
                .await?
                .is_some_and(|(_, b, _)| b.is_none())
        {
            Some(self.load_message(&record.msg_id).await?)
        } else {
            None
        };
        Ok(SessionMessageItem {
            record_id: record.record_id,
            msg_id: record.msg_id,
            direction,
            box_kind: record.box_kind,
            sort_key: record.sort_key,
            from: record.from,
            to: record.to,
            recipient_state,
            delivery,
            msg,
        })
    }

    async fn peek_box_internal(
        &self,
        mailbox: MailboxAddress,
        box_kind: MailboxKind,
        state_filter: Option<Vec<RecipientState>>,
        limit: Option<usize>,
        with_object: Option<bool>,
    ) -> std::result::Result<Vec<MailboxRecordWithObject>, RPCErrors> {
        let limit = Self::clamp_limit(limit, DEFAULT_PEEK_LIMIT, MAX_PEEK_LIMIT);
        let state_filter_ref = state_filter.as_deref();
        let records = self
            .load_box_records(&mailbox, &box_kind, state_filter_ref, true)
            .await?
            .into_iter()
            .take(limit)
            .collect::<Vec<_>>();

        let mut result = Vec::with_capacity(records.len());
        for record in records {
            result.push(self.build_record_view(record, with_object).await?);
        }
        Ok(result)
    }

    async fn list_box_by_time_internal(
        &self,
        mailbox: MailboxAddress,
        box_kind: MailboxKind,
        state_filter: Option<Vec<RecipientState>>,
        limit: Option<usize>,
        cursor_sort_key: Option<u64>,
        cursor_record_id: Option<String>,
        descending: Option<bool>,
        with_object: Option<bool>,
    ) -> std::result::Result<MailboxRecordPage, RPCErrors> {
        let descending = descending.unwrap_or(true);
        let limit = Self::clamp_limit(limit, DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT);
        let state_filter_ref = state_filter.as_deref();
        let records = self
            .load_box_records(&mailbox, &box_kind, state_filter_ref, descending)
            .await?;
        let records = Self::filter_after_cursor(
            records,
            cursor_sort_key,
            cursor_record_id.as_deref(),
            descending,
        );
        let has_more = records.len() > limit;
        let page_records = records.into_iter().take(limit).collect::<Vec<_>>();

        let mut items = Vec::with_capacity(page_records.len());
        for record in page_records {
            items.push(self.build_record_view(record, with_object).await?);
        }

        let (next_cursor_sort_key, next_cursor_record_id) = if has_more {
            if let Some(last) = items.last() {
                (
                    Some(last.record.sort_key),
                    Some(last.record.record_id.clone()),
                )
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

        Ok(MailboxRecordPage {
            items,
            next_cursor_sort_key,
            next_cursor_record_id,
        })
    }

    async fn set_read_state_internal(
        &self,
        group_id: DID,
        msg_id: ObjId,
        reader_did: DID,
        status: ReadReceiptState,
        reason: Option<String>,
        at_ms: Option<u64>,
    ) -> std::result::Result<MsgReceiptObj, RPCErrors> {
        let msg_key = msg_id.to_string();
        let in_memory = self.with_state_read(|state| Ok(state.messages.contains_key(&msg_key)))?;
        if !in_memory && !self.msg_box_db.has_message(&group_id, &msg_id).await? {
            return Err(RPCErrors::ReasonError(format!(
                "message {} not found",
                msg_id.to_string()
            )));
        }

        self.with_state_write(|state| {
            let receipt = MsgReceiptObj {
                msg_id: msg_id.clone(),
                iss: reader_did.clone(),
                reader: reader_did.clone(),
                group_id: Some(group_id.clone()),
                at_ms: at_ms.unwrap_or_else(Self::now_ms),
                status,
                reason,
            };
            let receipt_id = format!(
                "{}|{}|{}",
                group_id.to_string(),
                reader_did.to_string(),
                msg_id.to_string()
            );
            state.receipts.insert(receipt_id, receipt.clone());
            Ok(receipt)
        })
    }

    fn list_read_receipts_internal(
        &self,
        msg_id: ObjId,
        group_id: Option<DID>,
        reader: Option<DID>,
        limit: Option<usize>,
        offset: Option<u64>,
    ) -> std::result::Result<Vec<MsgReceiptObj>, RPCErrors> {
        self.with_state_read(|state| {
            let limit =
                Self::clamp_limit(limit, DEFAULT_READ_RECEIPT_LIMIT, MAX_READ_RECEIPT_LIMIT);
            let offset = Self::clamp_offset(offset);
            let mut receipts: Vec<MsgReceiptObj> = state
                .receipts
                .values()
                .filter(|receipt| receipt.msg_id == msg_id)
                .filter(|receipt| match group_id.as_ref() {
                    Some(group_id) => receipt.group_id.as_ref() == Some(group_id),
                    None => true,
                })
                .filter(|receipt| match reader.as_ref() {
                    Some(reader) => &receipt.reader == reader,
                    None => true,
                })
                .cloned()
                .collect();

            receipts.sort_by(|left, right| {
                right
                    .at_ms
                    .cmp(&left.at_ms)
                    .then_with(|| left.reader.to_string().cmp(&right.reader.to_string()))
            });

            Ok(receipts.into_iter().skip(offset).take(limit).collect())
        })
    }

    pub(crate) async fn get_message_internal(
        &self,
        msg_id: ObjId,
    ) -> std::result::Result<Option<MsgObject>, RPCErrors> {
        if let Some((_, body, _)) = self.groups.object(&msg_id).await? {
            return body
                .map(|body| {
                    serde_json::from_str(&body).map_err(|e| RPCErrors::ReasonError(e.to_string()))
                })
                .transpose();
        }
        if let Some(msg) =
            self.with_state_read(|state| Ok(state.messages.get(&msg_id.to_string()).cloned()))?
        {
            return Ok(Some(msg));
        }

        let runtime = get_buckyos_api_runtime()?;
        let named_store = runtime.get_local_named_store().await?;
        match named_store.get_object(&msg_id).await {
            Ok(msg_json) => {
                let msg = serde_json::from_str::<MsgObject>(&msg_json).map_err(|error| {
                    RPCErrors::ReasonError(format!(
                        "parse message {} from named_store failed: {}",
                        msg_id.to_string(),
                        error
                    ))
                })?;
                Ok(Some(msg))
            }
            Err(error) => {
                let error_text = error.to_string().to_ascii_lowercase();
                if error_text.contains("notfound") || error_text.contains("not found") {
                    Ok(None)
                } else {
                    Err(RPCErrors::ReasonError(format!(
                        "load message {} from named_store failed: {}",
                        msg_id.to_string(),
                        error
                    )))
                }
            }
        }
    }

    async fn update_ui_session_state_internal(
        &self,
        session_id: String,
        key: String,
        value: Value,
    ) -> std::result::Result<UiSessionStateEntry, RPCErrors> {
        let session_id = Self::normalize_ui_session_arg("session_id", &session_id)?;
        let key = Self::normalize_ui_session_arg("key", &key)?;
        self.msg_box_db
            .upsert_ui_session_state(&session_id, &key, &value, Self::now_ms())
            .await
    }

    async fn get_ui_session_state_internal(
        &self,
        session_id: String,
        key: String,
    ) -> std::result::Result<Option<UiSessionStateEntry>, RPCErrors> {
        let session_id = Self::normalize_ui_session_arg("session_id", &session_id)?;
        let key = Self::normalize_ui_session_arg("key", &key)?;
        self.msg_box_db
            .get_ui_session_state(&session_id, &key)
            .await
    }

    async fn list_ui_session_state_internal(
        &self,
        session_id: String,
    ) -> std::result::Result<Vec<UiSessionStateEntry>, RPCErrors> {
        let session_id = Self::normalize_ui_session_arg("session_id", &session_id)?;
        self.msg_box_db.list_ui_session_state(&session_id).await
    }

    async fn get_tunnel_cursor_internal(
        &self,
        tunnel_key: String,
        cursor_key: String,
    ) -> std::result::Result<Option<Value>, RPCErrors> {
        let tunnel_key = Self::normalize_ui_session_arg("tunnel_key", &tunnel_key)?;
        let cursor_key = Self::normalize_ui_session_arg("cursor_key", &cursor_key)?;
        self.msg_box_db
            .get_tunnel_cursor(&tunnel_key, &cursor_key)
            .await
    }

    async fn update_tunnel_cursor_internal(
        &self,
        tunnel_key: String,
        cursor_key: String,
        value: Value,
    ) -> std::result::Result<(), RPCErrors> {
        let tunnel_key = Self::normalize_ui_session_arg("tunnel_key", &tunnel_key)?;
        let cursor_key = Self::normalize_ui_session_arg("cursor_key", &cursor_key)?;
        self.msg_box_db
            .upsert_tunnel_cursor(&tunnel_key, &cursor_key, &value, Self::now_ms())
            .await
    }
}

#[async_trait]
impl TunnelIngressHandler for MessageCenter {
    async fn resolve_owner_principal(
        &self,
        agent: &DID,
        platform: &str,
        account_id: &str,
    ) -> std::result::Result<Option<DID>, RPCErrors> {
        let Some(owner) = self.token_verifier.get().agent_owner(agent).await? else {
            return Ok(None);
        };
        let contact = self
            .contact_mgr
            .find_binding_contact(platform, account_id, Some(agent))
            .await?;
        Ok((contact.as_ref() == Some(&owner)).then_some(owner))
    }
}

#[async_trait]
impl MsgCenterHandler for MessageCenter {
    async fn handle_dispatch(
        &self,
        msg: MsgObject,
        ingress_ctx: Option<IngressContext>,
        idempotency_key: Option<String>,
        ctx: RPCContext,
    ) -> std::result::Result<DispatchResult, RPCErrors> {
        self.authorize_resource(&ctx, "obj://msg-center/dispatch", "write")
            .await?;
        let mut ingress_ctx = ingress_ctx;
        if !crate::owner_session::is_in_process_call(&ctx) {
            if let Some(extra) = ingress_ctx
                .as_mut()
                .and_then(|ingress| ingress.extra.as_mut())
                .and_then(Value::as_object_mut)
            {
                extra.remove(INGRESS_PRINCIPAL_KEY);
            }
        }
        if Self::is_group_message(&msg) {
            Self::validate_ingress_message(&msg)?;
            return self
                .accept_group_message(&self.group_message_actor(&ctx, &msg).await?, msg, None)
                .await;
        }
        if !Self::is_group_message(&msg) {
            self.authorize_owner_write(&ctx, &msg.from).await?;
        }
        if !Self::is_group_message(&msg) {
            for did in &msg.to {
                if self.groups.load(did).await?.is_some() {
                    return Err(RPCErrors::ParseRequestError(
                        "hosted-group-requires-group-msg".into(),
                    ));
                }
            }
        }
        self.dispatch_internal(msg, ingress_ctx, idempotency_key, None)
            .await
    }

    async fn handle_post_send(
        &self,
        msg: MsgObject,
        idempotency_key: Option<String>,
        ctx: RPCContext,
    ) -> std::result::Result<PostSendResult, RPCErrors> {
        let mailbox = MailboxAddress::new(
            msg.from.clone(),
            Self::derive_session_id(&MailboxKind::Sent, &msg),
        )
        .map_err(RPCErrors::ParseRequestError)?;
        // An External user or a restricted session (Session Only guest) has
        // no mailbox here: it may only post into a group hosted by this Zone,
        // as a participant of it; no SENT record or mailbox is created.
        let caller = self.caller_identity(&ctx).await?;
        let guest = caller
            .as_ref()
            .is_some_and(|caller| caller.external || caller.restricted());
        if !(guest && Self::is_group_message(&msg)) {
            self.authorize_mailbox(&ctx, &mailbox, MailboxKind::Sent, "write")
                .await?;
        }
        self.authorize_outgoing_attachments(&ctx, &msg).await?;
        // Friend messages carry state msg-center keeps for the owner; only
        // the `contact.*` friend RPCs build them.
        if crate::friend_service::is_friend_message(&msg) {
            return Err(RPCErrors::ParseRequestError(
                "friend-messages-use-contact-rpc".into(),
            ));
        }
        if Self::is_group_message(&msg) {
            Self::validate_ingress_message(&msg)?;
            let actor = self.group_message_actor(&ctx, &msg).await?;
            if actor.did != msg.from {
                return Err(crate::group_types::denied("sender-mismatch"));
            }
            if msg.to.len() == 1 && self.groups.load(&msg.to[0]).await?.is_some() {
                if let Some(caller) = caller.as_ref().filter(|caller| caller.restricted()) {
                    Self::refuse_guest_attachments(Some(caller), &msg)?;
                    self.require_guest_session(caller, &actor, &msg).await?;
                }
                return self.post_hosted_group(&actor, msg).await;
            }
            if let Some(caller) = caller.as_ref().filter(|caller| caller.restricted()) {
                return Err(crate::owner_session::gate_denial(
                    buckyos_api::DenyReason::SessionKindNotAllowed,
                    &caller.user_id,
                ));
            }
            if guest {
                return Err(crate::group_types::denied(
                    "external-users-post-to-hosted-groups-only",
                ));
            }
        }
        self.post_send_internal(msg, idempotency_key).await
    }

    async fn handle_get_edit_capability(
        &self,
        msg: MsgObject,
        ctx: RPCContext,
    ) -> std::result::Result<MsgEditCapability, RPCErrors> {
        let mailbox = MailboxAddress::new(
            msg.from.clone(),
            Self::derive_session_id(&MailboxKind::Sent, &msg),
        )
        .map_err(RPCErrors::ParseRequestError)?;
        self.authorize_mailbox(&ctx, &mailbox, MailboxKind::Sent, "write")
            .await?;
        self.get_edit_capability_internal(msg).await
    }

    async fn handle_get_next(
        &self,
        mailbox: MailboxAddress,
        box_kind: MailboxKind,
        state_filter: Option<Vec<RecipientState>>,
        lock_on_take: Option<bool>,
        with_object: Option<bool>,
        ctx: RPCContext,
    ) -> std::result::Result<Option<MailboxRecordWithObject>, RPCErrors> {
        // Taking a record mutates its state: treat as a write of the mailbox.
        self.authorize_mailbox(
            &ctx,
            &mailbox,
            box_kind,
            if lock_on_take.unwrap_or(true) {
                "write"
            } else {
                "read"
            },
        )
        .await?;
        if box_kind == MailboxKind::GroupInbox {
            return Ok(self
                .list_group_mailbox(
                    &self.group_actor(&ctx).await?,
                    mailbox,
                    state_filter,
                    Some(1),
                    None,
                    None,
                    false,
                    with_object,
                )
                .await?
                .items
                .into_iter()
                .next());
        }
        self.get_next_internal(mailbox, box_kind, state_filter, lock_on_take, with_object)
            .await
    }

    async fn handle_get_next_delivery(
        &self,
        transport_did: DID,
        lock_on_take: Option<bool>,
        with_object: Option<bool>,
        ctx: RPCContext,
    ) -> std::result::Result<Option<DeliveryRecordWithObject>, RPCErrors> {
        self.authorize_resource(
            &ctx,
            &format!("obj://msg-center/delivery/{}", transport_did.to_string()),
            "write",
        )
        .await?;
        self.get_next_delivery_internal(transport_did, lock_on_take, with_object)
            .await
    }

    async fn handle_peek_box(
        &self,
        mailbox: MailboxAddress,
        box_kind: MailboxKind,
        state_filter: Option<Vec<RecipientState>>,
        limit: Option<usize>,
        with_object: Option<bool>,
        ctx: RPCContext,
    ) -> std::result::Result<Vec<MailboxRecordWithObject>, RPCErrors> {
        self.authorize_mailbox(&ctx, &mailbox, box_kind, "read")
            .await?;
        if box_kind == MailboxKind::GroupInbox {
            return Ok(self
                .list_group_mailbox(
                    &self.group_actor(&ctx).await?,
                    mailbox,
                    state_filter,
                    limit,
                    None,
                    None,
                    true,
                    with_object,
                )
                .await?
                .items);
        }
        self.peek_box_internal(mailbox, box_kind, state_filter, limit, with_object)
            .await
    }

    async fn handle_list_box_by_time(
        &self,
        mailbox: MailboxAddress,
        box_kind: MailboxKind,
        state_filter: Option<Vec<RecipientState>>,
        limit: Option<usize>,
        cursor_sort_key: Option<u64>,
        cursor_record_id: Option<String>,
        descending: Option<bool>,
        with_object: Option<bool>,
        ctx: RPCContext,
    ) -> std::result::Result<MailboxRecordPage, RPCErrors> {
        self.authorize_mailbox(&ctx, &mailbox, box_kind, "read")
            .await?;
        if box_kind == MailboxKind::GroupInbox {
            return self
                .list_group_mailbox(
                    &self.group_actor(&ctx).await?,
                    mailbox,
                    state_filter,
                    limit,
                    cursor_sort_key,
                    cursor_record_id,
                    descending.unwrap_or(true),
                    with_object,
                )
                .await;
        }
        self.list_box_by_time_internal(
            mailbox,
            box_kind,
            state_filter,
            limit,
            cursor_sort_key,
            cursor_record_id,
            descending,
            with_object,
        )
        .await
    }

    async fn handle_list_sessions(
        &self,
        owner: DID,
        limit: Option<usize>,
        cursor_updated_at_ms: Option<u64>,
        cursor_session_id: Option<String>,
        with_object: Option<bool>,
        lifecycle: Option<SessionListLifecycleFilter>,
        order_by: Option<SessionListOrder>,
        ctx: RPCContext,
    ) -> std::result::Result<SessionSummaryPage, RPCErrors> {
        self.authorize_owner_read(&ctx, &owner).await?;
        self.list_sessions_scoped(
            owner,
            limit,
            cursor_updated_at_ms,
            cursor_session_id,
            with_object,
            lifecycle,
            order_by,
        )
        .await
    }

    async fn handle_list_session(
        &self,
        owner: DID,
        session_id: String,
        limit: Option<usize>,
        cursor_sort_key: Option<u64>,
        cursor_record_id: Option<String>,
        descending: Option<bool>,
        with_object: Option<bool>,
        ctx: RPCContext,
    ) -> std::result::Result<SessionMessagePage, RPCErrors> {
        self.authorize_owner_read(&ctx, &owner).await?;
        self.list_session_scoped(
            owner,
            session_id,
            limit,
            cursor_sort_key,
            cursor_record_id,
            descending,
            with_object,
        )
        .await
    }

    async fn handle_open_app_session(
        &self,
        req: buckyos_api::MsgCenterOpenAppSessionReq,
        ctx: RPCContext,
    ) -> Result<buckyos_api::AppConversationReply<buckyos_api::OpenedAppSession>, RPCErrors> {
        self.open_app_session(req, &ctx).await
    }

    async fn handle_send_app_request(
        &self,
        req: buckyos_api::MsgCenterSendAppRequestReq,
        ctx: RPCContext,
    ) -> Result<buckyos_api::AppConversationReply<buckyos_api::AppRequestReceipt>, RPCErrors> {
        self.app_request(req.request, Some((req.text, req.attachments)), &ctx).await
    }

    async fn handle_get_app_request(
        &self,
        req: buckyos_api::MsgCenterGetAppRequestReq,
        ctx: RPCContext,
    ) -> Result<buckyos_api::AppConversationReply<buckyos_api::AppRequestReceipt>, RPCErrors> {
        self.app_request(req, None, &ctx).await
    }

    async fn handle_create_session(
        &self,
        req: MsgCenterCreateSessionReq,
        ctx: RPCContext,
    ) -> std::result::Result<OwnerSessionState, RPCErrors> {
        self.authorize_owner_write(&ctx, &req.owner).await?;
        self.create_session_internal(req).await
    }

    async fn handle_archive_session(
        &self,
        owner: DID,
        session_id: String,
        ctx: RPCContext,
    ) -> std::result::Result<OwnerSessionState, RPCErrors> {
        self.authorize_owner_write(&ctx, &owner).await?;
        self.set_session_lifecycle_internal(owner, session_id, SessionLifecycle::Archived)
            .await
    }

    async fn handle_restore_session(
        &self,
        owner: DID,
        session_id: String,
        ctx: RPCContext,
    ) -> std::result::Result<OwnerSessionState, RPCErrors> {
        self.authorize_owner_write(&ctx, &owner).await?;
        self.set_session_lifecycle_internal(owner, session_id, SessionLifecycle::Active)
            .await
    }

    async fn handle_delete_session(
        &self,
        owner: DID,
        session_id: String,
        ctx: RPCContext,
    ) -> std::result::Result<OwnerSessionState, RPCErrors> {
        self.authorize_owner_write(&ctx, &owner).await?;
        self.delete_session_internal(owner, session_id).await
    }

    async fn handle_clear_session(
        &self,
        owner: DID,
        session_id: String,
        ctx: RPCContext,
    ) -> std::result::Result<OwnerSessionState, RPCErrors> {
        self.authorize_owner_write(&ctx, &owner).await?;
        self.clear_session_internal(owner, session_id).await
    }

    async fn handle_get_session_state(
        &self,
        owner: DID,
        session_id: String,
        ctx: RPCContext,
    ) -> std::result::Result<Option<OwnerSessionState>, RPCErrors> {
        self.authorize_owner_read(&ctx, &owner).await?;
        self.get_session_state_internal(owner, session_id).await
    }

    async fn handle_list_conversations(
        &self,
        req: MsgCenterListConversationsReq,
        ctx: RPCContext,
    ) -> std::result::Result<PeerConversations, RPCErrors> {
        self.authorize_owner_read(&ctx, &req.owner).await?;
        self.list_conversations_internal(req).await
    }

    async fn handle_get_default_session(
        &self,
        req: MsgCenterGetDefaultSessionReq,
        ctx: RPCContext,
    ) -> std::result::Result<DefaultSession, RPCErrors> {
        // It may have to create one.
        self.authorize_owner_write(&ctx, &req.owner).await?;
        self.get_default_session_internal(req).await
    }

    async fn handle_set_default_session(
        &self,
        req: MsgCenterSetDefaultSessionReq,
        ctx: RPCContext,
    ) -> std::result::Result<DefaultSession, RPCErrors> {
        self.authorize_owner_write(&ctx, &req.owner).await?;
        self.set_default_session_internal(req).await
    }

    async fn handle_update_record_state(
        &self,
        record_id: String,
        new_state: RecipientState,
        ctx: RPCContext,
    ) -> std::result::Result<MailboxRecord, RPCErrors> {
        let record = self.authorize_record(&ctx, &record_id, "write").await?;
        self.update_record_state_internal(record, new_state).await
    }

    async fn handle_update_owner_ui_session_state(
        &self,
        owner: DID,
        session_id: String,
        key: String,
        value: Value,
        ctx: RPCContext,
    ) -> std::result::Result<UiSessionStateEntry, RPCErrors> {
        self.authorize_owner_write(&ctx, &owner).await?;
        self.update_owner_ui_session_state_internal(owner, session_id, key, value)
            .await
    }

    async fn handle_get_owner_ui_session_state(
        &self,
        owner: DID,
        session_id: String,
        key: String,
        ctx: RPCContext,
    ) -> std::result::Result<Option<UiSessionStateEntry>, RPCErrors> {
        self.authorize_owner_read(&ctx, &owner).await?;
        self.get_owner_ui_session_state_internal(owner, session_id, key)
            .await
    }

    async fn handle_list_owner_ui_session_state(
        &self,
        owner: DID,
        session_id: String,
        ctx: RPCContext,
    ) -> std::result::Result<Vec<UiSessionStateEntry>, RPCErrors> {
        self.authorize_owner_read(&ctx, &owner).await?;
        self.list_owner_ui_session_state_internal(owner, session_id)
            .await
    }

    async fn handle_update_record_session(
        &self,
        record_id: String,
        session_id: String,
        ctx: RPCContext,
    ) -> std::result::Result<MailboxRecord, RPCErrors> {
        let record = self.authorize_record(&ctx, &record_id, "write").await?;
        if record.msg_kind == MsgObjKind::GroupMsg
            || record.tags.iter().any(|t| t.starts_with("group:"))
        {
            return Err(RPCErrors::NoPermission("group-message-cannot-move".into()));
        }
        let mailbox = MailboxAddress::new(record.owner.clone(), Some(session_id.clone()))
            .map_err(RPCErrors::ParseRequestError)?;
        self.authorize_mailbox(&ctx, &mailbox, record.box_kind, "write")
            .await?;
        self.update_record_session_internal(record, session_id)
            .await
    }

    async fn handle_list_mailboxes(
        &self,
        owner: DID,
        box_kind: MailboxKind,
        ctx: RPCContext,
    ) -> std::result::Result<Vec<MailboxAddress>, RPCErrors> {
        if box_kind == MailboxKind::GroupInbox {
            let actor = self.group_actor(&ctx).await?;
            let sessions = self.group_sessions(&actor, &owner).await?;
            return sessions["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| {
                    MailboxAddress::try_from(i["session"].as_str().unwrap().to_string())
                        .map_err(RPCErrors::ParseRequestError)
                })
                .collect();
        }
        self.authorize_owner_read(&ctx, &owner).await?;
        self.msg_box_db.list_mailboxes(&owner, &box_kind).await
    }

    async fn handle_move_record(
        &self,
        record_id: String,
        mailbox: MailboxAddress,
        ctx: RPCContext,
    ) -> std::result::Result<MailboxRecord, RPCErrors> {
        let before = self.authorize_record(&ctx, &record_id, "write").await?;
        if before.msg_kind == MsgObjKind::GroupMsg
            || before.tags.iter().any(|t| t.starts_with("group:"))
        {
            return Err(RPCErrors::NoPermission("group-message-cannot-move".into()));
        }
        if mailbox.owner() != &before.owner {
            return Err(RPCErrors::ParseRequestError(
                "cannot move a record to another owner".into(),
            ));
        }
        self.authorize_mailbox(&ctx, &mailbox, before.box_kind, "write")
            .await?;
        let mut record = before.clone();
        record.mailbox = mailbox;
        record.session_id = record.mailbox.session_id().map(str::to_string);
        record.updated_at_ms = Self::now_ms().max(before.updated_at_ms + 1);
        if !self
            .msg_box_db
            .compare_update_record(&before, &record)
            .await?
        {
            return Err(RPCErrors::ReasonError(
                "mailbox record changed; retry".into(),
            ));
        }
        Self::publish_box_changed_event(&before, "move_out");
        Self::publish_box_changed_event(&record, "move_in");
        Ok(record)
    }

    async fn handle_report_delivery(
        &self,
        delivery_id: String,
        result_payload: DeliveryReportResult,
        ctx: RPCContext,
    ) -> std::result::Result<DeliveryRecord, RPCErrors> {
        self.authorize_resource(&ctx, "obj://msg-center/delivery", "write")
            .await?;
        self.report_delivery_internal(delivery_id, result_payload)
            .await
    }

    async fn handle_set_read_state(
        &self,
        group_id: DID,
        msg_id: ObjId,
        reader_did: DID,
        status: ReadReceiptState,
        reason: Option<String>,
        at_ms: Option<u64>,
        ctx: RPCContext,
    ) -> std::result::Result<MsgReceiptObj, RPCErrors> {
        self.authorize_owner_write(&ctx, &reader_did).await?;
        if let Some(g) = self.groups.load(&group_id).await? {
            let actor = self.group_actor(&ctx).await?;
            if actor.did != reader_did {
                return Err(RPCErrors::NoPermission("reader-mismatch".into()));
            }
            self.authorize_group_message(&actor, &msg_id).await?;
            let meta = g
                .messages
                .get(&msg_id.to_string())
                .ok_or_else(crate::group_types::missing)?;
            if status == ReadReceiptState::Readed {
                let mut tx = self.groups.begin(&group_id).await?;
                let marker = tx
                    .state
                    .read_markers
                    .entry(meta.session_id.clone().unwrap_or_default())
                    .or_default()
                    .entry(reader_did.to_string())
                    .or_default();
                *marker = (*marker).max(meta.session_seq);
                tx.commit().await?;
            }
            return Ok(MsgReceiptObj {
                msg_id,
                iss: reader_did.clone(),
                reader: reader_did,
                group_id: Some(group_id),
                at_ms: Self::now_ms(),
                status,
                reason,
            });
        }
        self.set_read_state_internal(group_id, msg_id, reader_did, status, reason, at_ms)
            .await
    }

    async fn handle_list_read_receipts(
        &self,
        msg_id: ObjId,
        group_id: Option<DID>,
        reader: Option<DID>,
        limit: Option<usize>,
        offset: Option<u64>,
        ctx: RPCContext,
    ) -> std::result::Result<Vec<MsgReceiptObj>, RPCErrors> {
        self.authorize_message(&ctx, &msg_id).await?;
        if let Some((group, _, _)) = self.groups.object(&msg_id).await? {
            if let Some(g) = self.groups.load(&group).await? {
                let actor = self.group_actor(&ctx).await?;
                let meta = g
                    .messages
                    .get(&msg_id.to_string())
                    .ok_or_else(crate::group_types::missing)?;
                let rules = g.rules(meta.session_id.as_deref())?;
                let audience = g.audience(meta.session_id.as_deref());
                let hidden = rules.receipts == "hidden"
                    || audience.len() > g.config()?.limits.receipts_max_members;
                if rules.receipts == "count" && reader.as_ref() != Some(&actor.did) {
                    return Ok(vec![]);
                }
                let mut receipts = vec![];
                for d in audience {
                    let d = DID::from_str(&d).map_err(|e| RPCErrors::ReasonError(e.to_string()))?;
                    if (hidden && d != actor.did)
                        || reader.as_ref().is_some_and(|r| r != &d)
                        || !g.visible_at(&d, meta)
                    {
                        continue;
                    }
                    let seq = g
                        .read_markers
                        .get(meta.session_id.as_deref().unwrap_or(""))
                        .and_then(|markers| markers.get(&d.to_string()))
                        .copied()
                        .unwrap_or(0);
                    if seq >= meta.session_seq {
                        receipts.push(MsgReceiptObj {
                            msg_id: msg_id.clone(),
                            iss: d.clone(),
                            reader: d,
                            group_id: Some(group.clone()),
                            at_ms: Self::now_ms(),
                            status: ReadReceiptState::Readed,
                            reason: None,
                        });
                    }
                }
                return Ok(receipts
                    .into_iter()
                    .skip(offset.unwrap_or(0) as usize)
                    .take(limit.unwrap_or(100).min(4096))
                    .collect());
            }
        }
        self.list_read_receipts_internal(msg_id, group_id, reader, limit, offset)
    }

    async fn handle_get_record(
        &self,
        record_id: String,
        with_object: Option<bool>,
        ctx: RPCContext,
    ) -> std::result::Result<Option<MailboxRecordWithObject>, RPCErrors> {
        let record = self.authorize_record(&ctx, &record_id, "read").await?;
        Ok(Some(self.build_record_view(record, with_object).await?))
    }

    async fn handle_get_message(
        &self,
        msg_id: ObjId,
        ctx: RPCContext,
    ) -> std::result::Result<Option<MsgObject>, RPCErrors> {
        self.authorize_message(&ctx, &msg_id).await?;
        self.get_message_internal(msg_id).await
    }

    async fn handle_update_ui_session_state(
        &self,
        session_id: String,
        key: String,
        value: Value,
        ctx: RPCContext,
    ) -> std::result::Result<UiSessionStateEntry, RPCErrors> {
        if let Some(owner) = self.caller_ui_state_owner(&ctx).await? {
            return self
                .handle_update_owner_ui_session_state(owner, session_id, key, value, ctx)
                .await;
        }
        self.authorize_resource(&ctx, "obj://msg-center/ui-state", "write")
            .await?;
        self.update_ui_session_state_internal(session_id, key, value)
            .await
    }

    async fn handle_get_ui_session_state(
        &self,
        session_id: String,
        key: String,
        ctx: RPCContext,
    ) -> std::result::Result<Option<UiSessionStateEntry>, RPCErrors> {
        if let Some(owner) = self.caller_ui_state_owner(&ctx).await? {
            return self
                .handle_get_owner_ui_session_state(owner, session_id, key, ctx)
                .await;
        }
        self.authorize_resource(&ctx, "obj://msg-center/ui-state", "read")
            .await?;
        self.get_ui_session_state_internal(session_id, key).await
    }

    async fn handle_list_ui_session_state(
        &self,
        session_id: String,
        ctx: RPCContext,
    ) -> std::result::Result<Vec<UiSessionStateEntry>, RPCErrors> {
        if let Some(owner) = self.caller_ui_state_owner(&ctx).await? {
            return self
                .handle_list_owner_ui_session_state(owner, session_id, ctx)
                .await;
        }
        self.authorize_resource(&ctx, "obj://msg-center/ui-state", "read")
            .await?;
        self.list_ui_session_state_internal(session_id).await
    }

    async fn handle_get_delivery(
        &self,
        delivery_id: String,
        _ctx: RPCContext,
    ) -> std::result::Result<Option<DeliveryRecord>, RPCErrors> {
        self.msg_box_db.get_delivery(&delivery_id).await
    }

    async fn handle_get_tunnel_cursor(
        &self,
        tunnel_key: String,
        cursor_key: String,
        _ctx: RPCContext,
    ) -> std::result::Result<Option<Value>, RPCErrors> {
        self.get_tunnel_cursor_internal(tunnel_key, cursor_key)
            .await
    }

    async fn handle_update_tunnel_cursor(
        &self,
        tunnel_key: String,
        cursor_key: String,
        value: Value,
        _ctx: RPCContext,
    ) -> std::result::Result<(), RPCErrors> {
        self.update_tunnel_cursor_internal(tunnel_key, cursor_key, value)
            .await
    }

    async fn handle_resolve_did(
        &self,
        platform: String,
        account_id: String,
        profile_hint: Option<Value>,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<DID, RPCErrors> {
        // Routing helpers: any verified caller, no restricted session.
        self.caller_identity(&ctx).await?;
        self.contact_mgr
            .resolve_did(platform, account_id, profile_hint, contact_mgr_owner)
            .await
    }

    async fn handle_resolve_endpoint_did(
        &self,
        platform: String,
        account_id: String,
        account_type: String,
        tunnel_instance_id: String,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<DID, RPCErrors> {
        self.caller_identity(&ctx).await?;
        self.contact_mgr
            .resolve_endpoint_did(
                platform,
                account_id,
                account_type,
                tunnel_instance_id,
                contact_mgr_owner,
            )
            .await
    }

    async fn handle_resolve_target(
        &self,
        contact_did: DID,
        selector: String,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<DID, RPCErrors> {
        self.caller_identity(&ctx).await?;
        self.contact_mgr
            .resolve_target(contact_did, selector, contact_mgr_owner)
            .await
    }

    async fn handle_resolve_contact_for_endpoint(
        &self,
        endpoint_did: DID,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<Option<DID>, RPCErrors> {
        self.caller_identity(&ctx).await?;
        self.contact_mgr
            .resolve_contact_for_endpoint(endpoint_did, contact_mgr_owner)
            .await
    }

    async fn handle_resolve_canonical_did(
        &self,
        did: DID,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<DID, RPCErrors> {
        self.caller_identity(&ctx).await?;
        self.contact_mgr
            .resolve_canonical_did(did, contact_mgr_owner)
            .await
    }

    async fn handle_list_alias_dids(
        &self,
        canonical_did: DID,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<Vec<DID>, RPCErrors> {
        self.caller_identity(&ctx).await?;
        self.contact_mgr
            .list_alias_dids(canonical_did, contact_mgr_owner)
            .await
    }

    async fn handle_get_preferred_binding(
        &self,
        did: DID,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<AccountBinding, RPCErrors> {
        self.caller_identity(&ctx).await?;
        self.contact_mgr
            .get_preferred_binding(did, contact_mgr_owner)
            .await
    }

    async fn handle_check_access_permission(
        &self,
        did: DID,
        context_id: Option<String>,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<AccessDecision, RPCErrors> {
        self.authorize_contact_scope(&ctx, contact_mgr_owner.as_ref(), false)
            .await?;
        self.contact_mgr
            .check_access_permission(did, context_id, contact_mgr_owner)
            .await
    }

    async fn handle_grant_temporary_access(
        &self,
        dids: Vec<DID>,
        context_id: String,
        duration_secs: u64,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<GrantTemporaryAccessResult, RPCErrors> {
        self.authorize_contact_scope(&ctx, contact_mgr_owner.as_ref(), true)
            .await?;
        self.contact_mgr
            .grant_temporary_access(dids, context_id, duration_secs, contact_mgr_owner)
            .await
    }

    async fn handle_block_contact(
        &self,
        did: DID,
        reason: Option<String>,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<(), RPCErrors> {
        self.authorize_contact_scope(&ctx, contact_mgr_owner.as_ref(), true)
            .await?;
        if let Some(owner) = contact_mgr_owner.as_ref().filter(|o| self.is_local_recipient(o)) {
            self.settle_friendship(owner, &did, false).await?;
        }
        self.contact_mgr
            .block_contact(did, reason, contact_mgr_owner)
            .await
    }

    async fn handle_import_contacts(
        &self,
        mut contacts: Vec<ImportContactEntry>,
        upgrade_to_friend: Option<bool>,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<ImportReport, RPCErrors> {
        self.authorize_contact_scope(&ctx, contact_mgr_owner.as_ref(), true)
            .await?;
        // Imported groupings are user tags; system and app tags have owners.
        for entry in contacts.iter_mut() {
            entry.tags.retain(|tag| {
                buckyos_api::contact_tag_kind(tag) == buckyos_api::ContactTagKind::User
            });
        }
        self.contact_mgr
            .import_contacts(contacts, upgrade_to_friend, contact_mgr_owner)
            .await
    }

    async fn handle_merge_contacts(
        &self,
        target_did: DID,
        source_did: DID,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<Contact, RPCErrors> {
        self.authorize_contact_scope(&ctx, contact_mgr_owner.as_ref(), true)
            .await?;
        self.contact_mgr
            .merge_contacts(target_did, source_did, contact_mgr_owner)
            .await
    }

    async fn handle_update_contact(
        &self,
        did: DID,
        patch: ContactPatch,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<Contact, RPCErrors> {
        self.authorize_contact_update(&ctx, contact_mgr_owner.as_ref())
            .await?;
        if patch.access_level == Some(AccessGroupLevel::Block) {
            if let Some(owner) = contact_mgr_owner.as_ref().filter(|o| self.is_local_recipient(o)) {
                self.settle_friendship(owner, &did, false).await?;
            }
        }
        self.contact_mgr
            .update_contact(did, patch, contact_mgr_owner)
            .await
    }

    async fn handle_get_contact(
        &self,
        did: DID,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<Option<Contact>, RPCErrors> {
        self.authorize_contact_scope(&ctx, contact_mgr_owner.as_ref(), false)
            .await?;
        let user_reads_system = self.user_reads_system_scope(&ctx, contact_mgr_owner.as_ref()).await?;
        let contact = self
            .contact_mgr
            .get_contact(did, contact_mgr_owner.clone())
            .await?
            .filter(|contact| {
                self.contact_visible(contact_mgr_owner.as_ref(), contact)
                    && !(user_reads_system && Self::is_zone_user_contact(contact))
            });
        Ok(match (contact, contact_mgr_owner.as_ref()) {
            (Some(contact), Some(owner)) => Some(self.with_current_projection(owner, contact).await),
            (contact, _) => contact,
        })
    }

    async fn handle_list_contacts(
        &self,
        query: ContactQuery,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<Vec<Contact>, RPCErrors> {
        self.authorize_contact_scope(&ctx, contact_mgr_owner.as_ref(), false)
            .await?;
        if !self.user_reads_system_scope(&ctx, contact_mgr_owner.as_ref()).await? {
            let contacts = self
                .contact_mgr
                .list_contacts(query, contact_mgr_owner.clone())
                .await?;
            if let Some(owner) = contact_mgr_owner.as_ref() {
                for contact in contacts.iter().filter(|c| c.source != buckyos_api::ContactSource::Shared) {
                    self.spawn_follow_published_profile(owner, &contact.did);
                }
            }
            return Ok(contacts);
        }
        // The system scope holds every Zone account for routing; a user sees
        // the Zone's users through its own projected address book only.
        let offset = query.offset.unwrap_or(0) as usize;
        let limit = query.limit.unwrap_or(100).clamp(1, 1000);
        let all = self
            .contact_mgr
            .list_contacts(
                ContactQuery {
                    offset: None,
                    limit: Some(usize::MAX),
                    ..query
                },
                None,
            )
            .await?;
        Ok(all
            .into_iter()
            .filter(|contact| !Self::is_zone_user_contact(contact))
            .skip(offset)
            .take(limit)
            .collect())
    }

    async fn handle_get_group_subscribers(
        &self,
        group_id: DID,
        limit: Option<usize>,
        offset: Option<u64>,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<Vec<DID>, RPCErrors> {
        self.authorize_contact_scope(&ctx, contact_mgr_owner.as_ref(), false)
            .await?;
        self.contact_mgr
            .get_group_subscribers(group_id, limit, offset, contact_mgr_owner)
            .await
    }

    async fn handle_set_group_subscribers(
        &self,
        group_id: DID,
        subscribers: Vec<DID>,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<SetGroupSubscribersResult, RPCErrors> {
        self.authorize_contact_scope(&ctx, contact_mgr_owner.as_ref(), true)
            .await?;
        self.contact_mgr
            .set_group_subscribers(group_id, subscribers, contact_mgr_owner)
            .await
    }

    async fn handle_contact_ext(
        &self,
        method: &str,
        params: Value,
        ctx: RPCContext,
    ) -> std::result::Result<Value, RPCErrors> {
        self.contact_ext_rpc(method, params, ctx).await
    }

    async fn handle_notify(
        &self,
        method: &str,
        params: Value,
        ctx: RPCContext,
    ) -> std::result::Result<Value, RPCErrors> {
        self.notify_rpc(method, params, ctx).await
    }
}
