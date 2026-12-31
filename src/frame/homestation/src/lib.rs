//! HomeStation service: personal publication stream, delivery inbox, reading pipeline,
//! evaluation service and comment network (architecture v0.7). One service serves every user
//! of the zone (`Host`), each with an own `Station`; plus the zone feed list. See README.md.

pub mod api;
pub mod audience;
pub mod auth;
pub mod backup_checklist;
pub mod comments;
pub mod contacts;
pub mod db;
pub mod delivery;
pub mod directory;
pub mod drafts;
pub mod error;
pub mod evaluation;
pub mod feedback;
pub mod garden;
pub mod host;
pub mod http;
pub mod ingress;
pub mod interact;
pub mod media_ref;
pub mod mentions;
pub mod notify;
pub mod obj_provider;
pub mod objects;
pub mod projection;
pub mod protocol;
pub mod publish;
pub mod pull;
pub mod resources;
pub mod rules;
pub mod scan;
pub mod selection;
pub mod settings;
pub mod sign;
pub mod sources;
pub mod standalone;
pub mod standalone_hub;
pub mod spider;
pub mod stream;
pub mod users;
pub mod zone;

/// A zone's in-process nfs-server for unit tests (shared with tests/ and examples/).
#[cfg(test)]
#[path = "../tests/common/nfs.rs"]
pub(crate) mod test_nfs;

use crate::contacts::CachedContacts;
use crate::db::Db;
use crate::directory::Directory;
use crate::evaluation::ModelClient;
use crate::objects::Storage;
use crate::protocol::HomeRef;
use crate::sign::Signer;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;
use tokio::sync::Notify;

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn now_s() -> u64 {
    (now_ms() / 1000) as u64
}

pub fn new_id(prefix: &str) -> String {
    let id = uuid::Uuid::new_v4().simple().to_string();
    format!("{prefix}-{}", &id[..16])
}

#[derive(Debug, Clone)]
pub struct StationConfig {
    /// The publisher identity this HomeStation serves: one user of the zone.
    pub owner: String,
    pub owner_name: String,
    /// Zone hostname: entries are `https://<zone>/home/<user>/...`.
    pub zone: String,
    /// The user's path segment (zone username).
    pub user: String,
    /// Act as a collector (§14): accept and index public submissions from anyone.
    pub collector: bool,
    /// Attach the admission disclosure (`candidate` / `preferred`) to `accepted` (§7.4).
    pub disclose_admission: bool,
    pub reading_window: usize,
    pub admission_batch: usize,
    pub candidate_retention_days: i64,
    pub behavior_retention_days: i64,
    pub prefetch: bool,
    pub max_prefetch_bytes: u64,
    pub pull_interval: Duration,
    pub delivery_interval: Duration,
    pub select_interval: Duration,
    /// Wait before a candidate whose resources could not be fetched is tried again; doubles up to an hour.
    pub resource_retry: Duration,
    pub comment_sync_interval: Duration,
    /// Directly reachable web for the Spider (off in tests that must stay offline).
    pub spider_enabled: bool,
    /// Set when this home belongs to a zone Agent (§4.3 zone-basis follows).
    pub agent: Option<crate::users::ZoneAgentRef>,
}

impl StationConfig {
    pub fn new(owner: &str, owner_name: &str, zone: &str, user: &str) -> Self {
        Self {
            owner: owner.to_string(),
            owner_name: owner_name.to_string(),
            zone: zone.to_ascii_lowercase(),
            user: user.to_string(),
            collector: false,
            disclose_admission: true,
            reading_window: 300,
            admission_batch: 12,
            candidate_retention_days: 14,
            behavior_retention_days: 7,
            prefetch: true,
            max_prefetch_bytes: 32 * 1024 * 1024,
            pull_interval: Duration::from_secs(300),
            delivery_interval: Duration::from_secs(30),
            select_interval: Duration::from_secs(60),
            resource_retry: Duration::from_secs(60),
            comment_sync_interval: Duration::from_secs(600),
            spider_enabled: true,
            agent: None,
        }
    }
}

#[derive(Default)]
pub struct Wakers {
    pub delivery: Notify,
    pub pull: Notify,
    pub select: Notify,
    pub comments: Notify,
}

pub struct Station {
    pub cfg: StationConfig,
    pub db: Db,
    pub signer: Signer,
    pub directory: Arc<dyn Directory>,
    /// Reads from and deliveries to other zones, as this station's owner (跨Zone登录断言契约).
    pub cross_zone: Arc<buckyos_api::CrossZoneClient>,
    pub contacts: CachedContacts,
    pub store: Arc<Storage>,
    pub http: reqwest::Client,
    pub model: Option<Arc<dyn ModelClient>>,
    pub wake: Wakers,
    pub(crate) retries: resources::Retries,
    versions: Mutex<BTreeMap<&'static str, u64>>,
    /// The zone-level service holding this station (zone feed, the other users).
    host: OnceLock<Weak<crate::host::Host>>,
    /// System Notify of the zone; none standalone (notifications are then dropped).
    notifier: OnceLock<Arc<dyn crate::notify::Notifier>>,
    /// The model the AI Thread wizard drafts with; falls back to `model`.
    wizard_model: OnceLock<Arc<dyn ModelClient>>,
}

pub const DOMAINS: &[&str] = &["reading", "candidates", "published", "comments", "saved", "sources", "prefs", "profile", "evaluation", "drafts", "mentions"];

impl Station {
    pub fn new(
        cfg: StationConfig,
        db: Db,
        signer: Signer,
        directory: Arc<dyn Directory>,
        cross_zone: Arc<buckyos_api::CrossZoneClient>,
        contacts: CachedContacts,
        store: Arc<Storage>,
        model: Option<Arc<dyn ModelClient>>,
    ) -> Arc<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::limited(5))
            .user_agent("BuckyOS-HomeStation/0.7")
            .build()
            .expect("http client");
        Arc::new(Self {
            cfg,
            db,
            signer,
            directory,
            cross_zone,
            contacts,
            store,
            http,
            model,
            wake: Wakers::default(),
            retries: Default::default(),
            versions: Mutex::new(DOMAINS.iter().map(|d| (*d, 0)).collect()),
            host: OnceLock::new(),
            notifier: OnceLock::new(),
            wizard_model: OnceLock::new(),
        })
    }

    pub fn owner(&self) -> &str {
        &self.cfg.owner
    }

    /// This user's home: `https://<zone>/home/<user>`.
    pub fn home(&self) -> HomeRef {
        HomeRef::new(&self.cfg.zone, &self.cfg.user)
    }

    pub fn attach_host(&self, host: Weak<crate::host::Host>) {
        let _ = self.host.set(host);
    }

    pub fn host(&self) -> Option<Arc<crate::host::Host>> {
        self.host.get().and_then(Weak::upgrade)
    }

    pub fn set_notifier(&self, notifier: Arc<dyn crate::notify::Notifier>) {
        let _ = self.notifier.set(notifier);
    }

    pub fn set_wizard_model(&self, model: Arc<dyn ModelClient>) {
        let _ = self.wizard_model.set(model);
    }

    pub fn wizard_model(&self) -> Option<Arc<dyn ModelClient>> {
        self.wizard_model.get().cloned().or_else(|| self.model.clone())
    }

    /// The notice text `homestation.<name>` in the user's language.
    async fn notice_text(&self, name: &str, vars: &[(&str, &str)]) -> String {
        buckyos_api::notice_text(buckyos_api::user_locale(&self.cfg.user).await, &format!("homestation.{name}"), vars)
    }

    /// Tells the user something through System Notify; without one (standalone) or for an
    /// Agent's home (not a zone user) nothing happens.
    pub async fn notify(&self, title: &str, message: &str, key: &str) {
        self.notify_event(title, message, key, None, "/homestation".into()).await;
    }

    async fn notify_event(&self, title: &str, message: &str, key: &str, event: Option<&str>, link: String) {
        let Some(notifier) = self.notifier.get().filter(|_| self.cfg.agent.is_none()) else { return };
        let mut req = buckyos_api::NotifySendReq::notice(&self.cfg.user, title, message, format!("{key}:{}", self.cfg.user));
        req.level = match event {
            Some("home.follow" | "home.unfollow") => Some(buckyos_api::NotifyLevel::Quiet),
            Some(_) => Some(buckyos_api::NotifyLevel::Timely),
            None => None,
        };
        req.source = Some(buckyos_api::NotifySource {
            event_type: event.map(str::to_string), link: Some(link), ..Default::default()
        });
        for attempt in 0..3 {
            match notifier.notify(req.clone()).await {
                Ok(()) => return,
                Err(error) => log::warn!("notification {key} for {} not sent: {error}", self.cfg.user),
            }
            if attempt < 2 {
                tokio::time::sleep(std::time::Duration::from_millis(200 << attempt)).await;
            }
        }
    }

    /// Change counters the UI polls to revalidate its lists.
    pub fn bump(&self, domains: &[&'static str]) {
        let mut versions = self.versions.lock().unwrap();
        for domain in domains {
            *versions.entry(domain).or_insert(0) += 1;
        }
    }

    pub fn versions(&self) -> BTreeMap<&'static str, u64> {
        self.versions.lock().unwrap().clone()
    }

    /// Background loops: delivery retries, follow sync, reading pipeline, comment tracking.
    pub fn start_workers(self: &Arc<Self>) {
        let station = self.clone();
        tokio::spawn(async move { station.delivery_loop().await });
        let station = self.clone();
        tokio::spawn(async move { station.pull_loop().await });
        let station = self.clone();
        tokio::spawn(async move { station.selection_loop().await });
        let station = self.clone();
        tokio::spawn(async move { station.comment_sync_loop().await });
        let station = self.clone();
        tokio::spawn(async move { station.housekeeping_loop().await });
    }

    async fn housekeeping_loop(self: Arc<Self>) {
        // Friends are synced once here and then on every Message Center contact
        // change (`contacts_changed`), not polled.
        if let Err(e) = self.sync_friends().await {
            log::warn!("friend sync failed: {e}");
        }
        if let Err(e) = self.sync_zone_relations().await {
            log::warn!("zone relation sync failed: {e}");
        }
        if let Err(e) = self.reconcile_following().await {
            log::warn!("following tag reconciliation failed: {e}");
        }
        if let Err(e) = self.reconcile_public_provision().await {
            log::warn!("public provision reconciliation failed: {e}");
        }
        loop {
            if let Err(e) = self.purge_behavior().await {
                log::warn!("behavior purge failed: {e}");
            }
            if let Err(e) = self.expire_candidates().await {
                log::warn!("candidate expiry failed: {e}");
            }
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    }

    /// Message Center changed the owner's contacts: relations take effect now.
    pub async fn contacts_changed(&self) {
        if let Err(e) = self.sync_friends().await {
            log::warn!("friend sync after contact change failed: {e}");
        }
        if let Err(e) = self.reconcile_following().await {
            log::warn!("following tag reconciliation failed: {e}");
        }
    }
}

/// Stable display hue for an identity.
pub fn hue_of(did: &str) -> u32 {
    let mut hash: u32 = 2166136261;
    for b in did.bytes() {
        hash ^= b as u32;
        hash = hash.wrapping_mul(16777619);
    }
    hash % 360
}
