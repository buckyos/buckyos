//! What every landing side of a pikg shares (design/pikg/types.md): the security level (who signed it),
//! the content class (what kind of code it carries), the risk level computed from both plus the
//! source, the version rule (rule 4) and the minimum record fields (rule 3).

use config_feed::{EffectivePublisher, EffectiveSettings, SettingOrigin, TrustDocument};
use serde::{Deserialize, Serialize};

use crate::app_doc::{AppDoc, AppType};
use crate::app_install::{InstallPolicy, PikgActorKind};

/// The trust domain of package signatures in config_feed's publisher trust table (`trust["pikg"]`, else
/// `trust["*"]`).
pub const PIKG_TRUST_DOMAIN: &str = "pikg";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PikgSecurityLevel {
    /// Shipped with the system or preinstalled; not assessed by the table.
    System,
    /// Verified signature by a publisher the Zone's publisher trust table trusts for `pikg` with this key, or by the
    /// AppDoc controller whose DID has authoritative resolution evidence (`PikgTrustedBy` says which).
    Trusted,
    /// Verified signature by one of the installer's contacts.
    Friend,
    /// Verified signature by a user of this Zone, or by one of their Agents (`SignerDirectory::agents`).
    SelfSigned,
    /// Verified signature by a signer none of the above recognizes.
    Stranger,
    /// No `APPDOC.jwt` (development).
    Unsigned,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PikgContentClass {
    NoCode,
    AgentText,
    SandboxedCode,
    NodeCode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PikgRiskLevel {
    Low,
    Medium,
    High,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PikgSourceKind {
    /// A file in the Zone picked by the installer.
    ZoneFile,
    /// Bytes uploaded from the installer's device.
    #[default]
    Upload,
    /// An attachment received in a message.
    Message,
    /// A link (`/sysdlg/app_installer?identifier=…`, jump action).
    Link,
    /// The command line.
    Cli,
    /// The installer's own shelf in this Zone's Repo.
    Shelf,
    /// Shipped with the system.
    System,
}

/// A verified `APPDOC.jwt`: who signed it. The reader only exposes it after the signature checked out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PikgSignature {
    pub signer_did: String,
    /// Ed25519 public key (`x` of the JWK, base64url) the signature was verified with.
    pub public_key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PikgTrust {
    pub security_level: PikgSecurityLevel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer: Option<PikgSignature>,
    pub content_class: PikgContentClass,
    pub risk_level: PikgRiskLevel,
    pub source: PikgSourceKind,
    /// What the confirmation page lists on its own when the risk is not low:
    /// `executes_on_node`, `html_controls`, `permissions`, `container_param`, `start_param`, `sync_code`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub risk_items: Vec<String>,
    /// Why the signature is `trusted`; only with that level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trusted_by: Option<PikgTrustedBy>,
    /// An Agent acts and nobody here vouches for the package (`unsigned`, `stranger`): the risk counts it as coming
    /// from outside (a message or a link) whatever `source` says (`risk_level_for`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub counted_as_outside: bool,
}

impl PikgTrust {
    /// The same assessment for the actor who acts (rule A): for an Agent, an unsigned package, or one by a stranger,
    /// counts as coming from outside.
    pub fn for_actor(mut self, actor: PikgActorKind) -> Self {
        let risk = risk_level_for(self.content_class, self.security_level, self.source, actor);
        self.risk_level = self.risk_level.max(risk);
        self.counted_as_outside = counts_as_outside(self.security_level, self.source, actor);
        self
    }

    /// Attaches why the signer is trusted; dropped unless the level is `trusted`.
    pub fn with_trusted_by(mut self, trusted_by: Option<PikgTrustedBy>) -> Self {
        self.trusted_by = trusted_by.filter(|_| self.security_level == PikgSecurityLevel::Trusted);
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PikgTrustBasis {
    /// The publisher trust table (config_feed defaults, then `system/publisher_trust`) has the signer's DID with
    /// this key and trust above 0 for `pikg`.
    PublisherTable,
    /// The signer is the AppDoc controller (or the App DID of an identifier install) and its DID resolves with
    /// authoritative evidence to the signing key.
    Resolution,
    /// An identifier install whose AppDoc came from a signed config_feed namespace (`domain`): `publisher` is the
    /// DID that signed the snapshot, or `preinstalled` for the copy built into BuckyOS (model Apps, `local-models`).
    ConfigFeed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PikgTrustedBy {
    pub via: PikgTrustBasis,
    /// The DID of the publisher entry or of the resolved controller.
    pub publisher: String,
    /// `publisher_table`: the `kid` of the matching key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kid: Option<String>,
    /// `publisher_table`: `default` (shipped with BuckyOS) or `system` (written by an administrator).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<SettingOrigin>,
    /// `publisher_table`: the trust that applied, read from `domain` (`pikg`, or `*` when `pikg` is not set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
}

pub fn content_class_of(app_type: AppType, has_html_controls: bool) -> PikgContentClass {
    match app_type {
        // model: weights are parsed by a third-party engine running as node_daemon (local-model-runtime-todo §4.3)
        AppType::AppService | AppType::Agent | AppType::ExtTools | AppType::Service | AppType::Model => {
            PikgContentClass::NodeCode
        }
        AppType::Web => PikgContentClass::SandboxedCode,
        AppType::AgentSkills => PikgContentClass::AgentText,
        AppType::Aiws => {
            if has_html_controls {
                PikgContentClass::SandboxedCode
            } else {
                PikgContentClass::NoCode
            }
        }
    }
}

fn bump(level: PikgRiskLevel) -> PikgRiskLevel {
    match level {
        PikgRiskLevel::Low => PikgRiskLevel::Medium,
        PikgRiskLevel::Medium | PikgRiskLevel::High => PikgRiskLevel::High,
    }
}

/// The risk table (design/pikg/types.md): content class × security level, then one step up for an
/// unsigned package that came from a message or a link (no-code stays low).
pub fn risk_level_of(
    class: PikgContentClass,
    level: PikgSecurityLevel,
    source: PikgSourceKind,
) -> PikgRiskLevel {
    let vouched = matches!(
        level,
        PikgSecurityLevel::System | PikgSecurityLevel::Trusted | PikgSecurityLevel::SelfSigned
    );
    let base = match class {
        PikgContentClass::NoCode => return PikgRiskLevel::Low,
        PikgContentClass::NodeCode => {
            if level == PikgSecurityLevel::System {
                PikgRiskLevel::Low
            } else if vouched {
                PikgRiskLevel::Medium
            } else {
                PikgRiskLevel::High
            }
        }
        PikgContentClass::SandboxedCode | PikgContentClass::AgentText => {
            if vouched {
                PikgRiskLevel::Low
            } else {
                PikgRiskLevel::Medium
            }
        }
    };
    let unsigned_from_outside = matches!(
        level,
        PikgSecurityLevel::Unsigned | PikgSecurityLevel::Stranger
    ) && matches!(source, PikgSourceKind::Message | PikgSourceKind::Link);
    if unsigned_from_outside {
        bump(base)
    } else {
        base
    }
}

/// Whether the risk of a package counts it as coming from outside although its declared source is local: an Agent
/// acts, and nobody here vouches for the package (no signature, or a stranger's). The source is what the caller says;
/// an Agent saying `cli` or `zone_file` does not lower the risk of a package nobody signed. A package the Agent built
/// is signed by the Agent (`buckyos pikg sign`), which makes it `self_signed`.
pub fn counts_as_outside(level: PikgSecurityLevel, source: PikgSourceKind, actor: PikgActorKind) -> bool {
    actor == PikgActorKind::Agent
        && matches!(level, PikgSecurityLevel::Unsigned | PikgSecurityLevel::Stranger)
        && !matches!(source, PikgSourceKind::Message | PikgSourceKind::Link)
}

/// `risk_level_of` for the actor who installs (rule A): when an Agent acts, an unsigned package (or one by a stranger)
/// is rated as if it came from a message or a link. Every landing side uses it with the actor it serves, and records
/// the risk it returns.
pub fn risk_level_for(
    class: PikgContentClass,
    level: PikgSecurityLevel,
    source: PikgSourceKind,
    actor: PikgActorKind,
) -> PikgRiskLevel {
    let source = if counts_as_outside(level, source, actor) {
        PikgSourceKind::Message
    } else {
        source
    };
    risk_level_of(class, level, source)
}

/// `NORMAL` for a trusted signature (and the system), `LOCAL_DEVELOPER` for everything else (S5).
pub fn install_policy_for(level: PikgSecurityLevel) -> InstallPolicy {
    match level {
        PikgSecurityLevel::System => InstallPolicy::SystemInternal,
        PikgSecurityLevel::Trusted => InstallPolicy::Normal,
        _ => InstallPolicy::LocalDeveloper,
    }
}

/// Risk items read off the AppDoc and the content class.
pub fn risk_items_of(app_doc: &AppDoc, class: PikgContentClass) -> Vec<String> {
    let mut items = Vec::new();
    if class == PikgContentClass::NodeCode {
        items.push("executes_on_node".to_string());
    }
    if app_doc.get_app_type() == AppType::Aiws && class == PikgContentClass::SandboxedCode {
        items.push("html_controls".to_string());
    }
    if !app_doc.permissions.is_empty() {
        items.push("permissions".to_string());
    }
    if app_doc.service_config_tips.container_param.is_some() {
        items.push("container_param".to_string());
    }
    if app_doc.service_config_tips.start_param.is_some() {
        items.push("start_param".to_string());
    }
    items
}

pub fn assess(
    app_doc: &AppDoc,
    has_html_controls: bool,
    security_level: PikgSecurityLevel,
    signer: Option<PikgSignature>,
    source: PikgSourceKind,
) -> PikgTrust {
    let content_class = content_class_of(app_doc.get_app_type(), has_html_controls);
    PikgTrust {
        security_level,
        signer,
        content_class,
        risk_level: risk_level_of(content_class, security_level, source),
        source,
        risk_items: risk_items_of(app_doc, content_class),
        trusted_by: None,
        counted_as_outside: false,
    }
}

/// Facts the signer is classified against (G3). Loaded per installation by the landing side
/// (`load_signer_directory`). A DID only counts together with its key: the `kid` of an `APPDOC.jwt` is the signer's
/// own claim, so a DID with an unknown key vouches for nothing.
#[derive(Clone, Debug, Default)]
pub struct SignerDirectory {
    /// `(user DID, Ed25519 public key x)` of every user of this Zone.
    pub zone_users: Vec<(String, String)>,
    /// The Agents of this Zone's users: an Agent signs what it builds (`agent.sign_app_doc`), and its signature counts
    /// as self-signed, like its owner's.
    pub agents: Vec<ZoneAgentSigner>,
    /// `(contact DID, public key x when known)` of the installer's contacts; an unknown key does not match.
    pub contacts: Vec<(String, Option<String>)>,
    /// The Zone's publisher trust table (`publisher_table`); empty when it cannot be read.
    pub publishers: Vec<EffectivePublisher>,
}

/// An Agent of this Zone as a signer: its DID, its owner (a Zone user id) and the Ed25519 key of its AgentDocument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneAgentSigner {
    pub did: String,
    pub owner_user_id: String,
    /// `x` of the AgentDocument's `#main_key` (base64url).
    pub public_key: String,
}

impl ZoneAgentSigner {
    /// The signer an AgentSpec stands for, when the spec is valid and its document names an Ed25519 key.
    pub fn of_spec(owner_user_id: &str, spec: &crate::AgentSpec) -> Option<Self> {
        spec.validate().ok()?;
        if spec.binding.target_app_instance_id.owner_user_id() != owner_user_id {
            return None;
        }
        let public_key = spec.agent_doc.get_default_key().as_ref().and_then(jwk_x)?;
        Some(Self {
            did: spec.agent_did.to_string(),
            owner_user_id: owner_user_id.to_string(),
            public_key,
        })
    }
}

/// The effective publisher trust table for packages: config_feed's defaults, then the stored `system/publisher_trust`
/// replacing whole entries by `did` (design/arch/config_feed.md §2). The node-local test layer is not used.
pub fn publisher_table(stored: Option<&TrustDocument>) -> Vec<EffectivePublisher> {
    EffectiveSettings::compose(
        config_feed::default_publishers(),
        Vec::new(),
        stored,
        None,
        None,
    )
    .publishers
}

fn publisher_entry<'a>(did: &str, directory: &'a SignerDirectory) -> Option<&'a EffectivePublisher> {
    directory.publishers.iter().find(|publisher| publisher.entry.did == did)
}

/// The table sets trust below 0 for `pikg` (or `*` when `pikg` is not set) for this DID: its packages are never
/// trusted, not even through resolution evidence.
pub fn publisher_refuses_packages(did: &str, directory: &SignerDirectory) -> bool {
    publisher_entry(did, directory).is_some_and(|publisher| {
        let trust = &publisher.entry.trust;
        trust
            .get(PIKG_TRUST_DOMAIN)
            .or_else(|| trust.get(config_feed::ANY_DOMAIN))
            .is_some_and(|value| *value < 0)
    })
}

/// The table entry that makes this signer trusted: its DID is in the table, the signing key is one of its keys and
/// its trust for `pikg` is above 0.
fn trusted_by_table(signer: &PikgSignature, directory: &SignerDirectory) -> Option<PikgTrustedBy> {
    let publisher = publisher_entry(&signer.signer_did, directory)?;
    let trust = publisher.entry.trust_for(PIKG_TRUST_DOMAIN);
    if trust <= 0 {
        return None;
    }
    let key = publisher
        .entry
        .keys
        .iter()
        .find(|key| jwk_x(&key.jwk).as_deref() == Some(signer.public_key.as_str()))?;
    let domain = if publisher.entry.trust.contains_key(PIKG_TRUST_DOMAIN) {
        PIKG_TRUST_DOMAIN
    } else {
        config_feed::ANY_DOMAIN
    };
    Some(PikgTrustedBy {
        via: PikgTrustBasis::PublisherTable,
        publisher: publisher.entry.did.clone(),
        kid: Some(key.kid.clone()),
        origin: Some(publisher.origin),
        trust: Some(trust),
        domain: Some(domain.to_string()),
    })
}

/// The key a `did:dev:<x>` carries in its id.
fn did_embedded_key(did: &str) -> Option<String> {
    use base64::Engine;
    let did = name_lib::DID::from_str(did).ok()?;
    let key = did.get_ed25519_auth_key()?;
    Some(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(key))
}

pub fn classify_signer(signer: Option<&PikgSignature>, directory: &SignerDirectory) -> PikgSecurityLevel {
    classify_signer_with_reason(signer, directory).0
}

/// `classify_signer` and, for `trusted`, the table entry that made it so.
pub fn classify_signer_with_reason(
    signer: Option<&PikgSignature>,
    directory: &SignerDirectory,
) -> (PikgSecurityLevel, Option<PikgTrustedBy>) {
    let Some(signer) = signer else {
        return (PikgSecurityLevel::Unsigned, None);
    };
    if did_embedded_key(&signer.signer_did).is_some_and(|key| key != signer.public_key) {
        return (PikgSecurityLevel::Stranger, None);
    }
    if let Some(trusted_by) = trusted_by_table(signer, directory) {
        return (PikgSecurityLevel::Trusted, Some(trusted_by));
    }
    let is = |did: &str, key: &str| did == signer.signer_did && key == signer.public_key;
    if directory.zone_users.iter().any(|(did, key)| is(did, key))
        || directory.agents.iter().any(|agent| is(&agent.did, &agent.public_key))
    {
        return (PikgSecurityLevel::SelfSigned, None);
    }
    if directory
        .contacts
        .iter()
        .any(|(did, key)| key.as_deref().is_some_and(|key| is(did, key)))
    {
        return (PikgSecurityLevel::Friend, None);
    }
    (PikgSecurityLevel::Stranger, None)
}

/// The whole G3 rule for a verified signer: the table, the Zone's users, the installer's contacts (a contact's key is
/// resolved when only its DID is known), then the second way to be trusted: the signer is the AppDoc controller and
/// its DID resolves with authoritative evidence to the signing key. A DID the table refuses for packages does not get
/// the second way either.
pub async fn classify_signer_resolving(
    signer: Option<&PikgSignature>,
    controller_did: &str,
    mut directory: SignerDirectory,
) -> (PikgSecurityLevel, Option<PikgTrustedBy>) {
    let Some(signer) = signer else {
        return (PikgSecurityLevel::Unsigned, None);
    };
    resolve_contact_key(&mut directory, signer).await;
    let (level, trusted_by) = classify_signer_with_reason(Some(signer), &directory);
    if level != PikgSecurityLevel::Trusted
        && controller_did == signer.signer_did
        && !publisher_refuses_packages(&signer.signer_did, &directory)
    {
        if let Some((key, true)) = resolve_signer_key(&signer.signer_did).await {
            if key == signer.public_key {
                return (
                    PikgSecurityLevel::Trusted,
                    Some(PikgTrustedBy {
                        via: PikgTrustBasis::Resolution,
                        publisher: signer.signer_did.clone(),
                        kid: None,
                        origin: None,
                        trust: None,
                        domain: None,
                    }),
                );
            }
        }
    }
    (level, trusted_by)
}

const RESOLVE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);
const DIRECTORY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// The Ed25519 key a DID's current document names, and whether that document has authoritative evidence
/// (published, or from an authority source; the rule `app_install_resolver` uses for App DIDs). None when the DID
/// does not resolve within a few seconds.
pub async fn resolve_signer_key(did: &str) -> Option<(String, bool)> {
    if let Some(key) = did_embedded_key(did) {
        return Some((key, false));
    }
    let did = name_lib::DID::from_str(did).ok()?;
    let opts = name_client::ResolveOpts::default().with_timeout(RESOLVE_TIMEOUT);
    let resolved = tokio::time::timeout(
        RESOLVE_TIMEOUT + std::time::Duration::from_secs(1),
        name_client::resolve_did_ex(&did, None, name_client::Revision::current(), opts),
    )
    .await
    .ok()?
    .ok()?;
    let choice = resolved.select(&name_client::Revision::current())?;
    let authoritative =
        choice.report.is_published || choice.source.tier == name_client::SourceTier::Authority;
    let document = name_lib::parse_did_doc(choice.doc.clone()).ok()?;
    let (_, jwk) = document.get_auth_key(None)?;
    let key = name_lib::get_x_from_jwk(&jwk).ok()?;
    Some((key, authoritative))
}

fn jwk_x(jwk: &jsonwebtoken::jwk::Jwk) -> Option<String> {
    name_lib::get_x_from_jwk(jwk).ok()
}

async fn read_stored_publisher_trust() -> Result<Option<TrustDocument>, String> {
    let runtime = crate::get_buckyos_api_runtime().map_err(|err| err.to_string())?;
    let client = runtime
        .get_system_config_client()
        .await
        .map_err(|err| err.to_string())?;
    match client.get(config_feed::PUBLISHER_TRUST_KEY).await {
        Ok(value) if value.value.trim().is_empty() => Ok(None),
        Ok(value) => config_feed::parse_trust_document(&value.value)
            .map(Some)
            .map_err(|err| err.to_string()),
        Err(crate::SystemConfigError::KeyNotFound(_)) => Ok(None),
        Err(err) => Err(err.to_string()),
    }
}

/// `publisher_table` with what this Zone stores. When `system/publisher_trust` cannot be read the table is empty
/// rather than the defaults, so an administrator's refusal is never lost.
pub async fn load_publisher_table() -> Vec<EffectivePublisher> {
    match tokio::time::timeout(RESOLVE_TIMEOUT, read_stored_publisher_trust()).await {
        Ok(Ok(stored)) => publisher_table(stored.as_ref()),
        Ok(Err(err)) => {
            log::warn!(
                "signer directory: {}: {err}; no publisher is trusted",
                config_feed::PUBLISHER_TRUST_KEY
            );
            Vec::new()
        }
        Err(_) => {
            log::warn!(
                "signer directory: {} took too long; no publisher is trusted",
                config_feed::PUBLISHER_TRUST_KEY
            );
            Vec::new()
        }
    }
}

/// Loads what `classify_signer` needs for one installer: the publisher trust table, this Zone's users (and its owner)
/// with their keys, and the installer's contacts (keys known without the network only for `did:dev`). Whatever
/// cannot be read is left out, which only lowers the level a signer gets.
pub async fn load_signer_directory(installer_user_id: &str) -> SignerDirectory {
    let mut directory = SignerDirectory {
        publishers: load_publisher_table().await,
        ..Default::default()
    };
    let runtime = match crate::get_buckyos_api_runtime() {
        Ok(runtime) => runtime,
        Err(err) => {
            log::warn!("signer directory: no runtime: {err}");
            return directory;
        }
    };
    if let Some(zone) = runtime.get_zone_config() {
        if let Ok(zone_doc) = zone.zone_document() {
            if let Some(key) = zone_doc.get_default_key().as_ref().and_then(jwk_x) {
                directory.zone_users.push((zone_doc.owner.to_string(), key));
            }
        }
    }
    let mut installer_did: Option<name_lib::DID> = None;
    let mut users_with_agents = Vec::new();
    match runtime.get_control_panel_client().await {
        Ok(client) => match client.get_user_list().await {
            Ok(users) => {
                for user_id in users {
                    if user_id == "root" {
                        continue;
                    }
                    if let Ok(settings) = client.get_user_settings_by_username(&user_id).await {
                        if matches!(settings.state, crate::UserState::Deleted) {
                            continue;
                        }
                    }
                    users_with_agents.push(user_id.clone());
                    let Ok(doc) = client.get_user_config(&user_id).await else {
                        continue;
                    };
                    if user_id == installer_user_id {
                        installer_did = Some(doc.id.clone());
                    }
                    if let Some(key) = doc.get_default_key().as_ref().and_then(jwk_x) {
                        let entry = (doc.id.to_string(), key);
                        if !directory.zone_users.contains(&entry) {
                            directory.zone_users.push(entry);
                        }
                    }
                }
            }
            Err(err) => log::warn!("signer directory: list users: {err}"),
        },
        Err(err) => log::warn!("signer directory: control panel client: {err}"),
    }
    match runtime.get_system_config_client().await {
        Ok(client) => {
            for user_id in &users_with_agents {
                directory
                    .agents
                    .extend(load_zone_agents(&client, user_id).await);
            }
        }
        Err(err) => log::warn!("signer directory: system config client: {err}"),
    }
    let Some(installer_did) = installer_did else {
        return directory;
    };
    const PAGE: usize = 1000;
    const MAX_PAGES: u64 = 20;
    for page in 0..MAX_PAGES {
        let client = match runtime.get_msg_center_client().await {
            Ok(client) => client,
            Err(err) => {
                log::warn!("signer directory: msg center client: {err}");
                break;
            }
        };
        let query = crate::ContactQuery {
            offset: Some(page * PAGE as u64),
            limit: Some(PAGE),
            ..Default::default()
        };
        let contacts = match client.list_contacts(query, Some(installer_did.clone())).await {
            Ok(contacts) => contacts,
            Err(err) => {
                log::warn!("signer directory: contacts of {installer_user_id}: {err}");
                break;
            }
        };
        let count = contacts.len();
        for contact in contacts {
            let did = contact.did.to_string();
            let key = did_embedded_key(&did);
            directory.contacts.push((did, key));
        }
        if count < PAGE {
            break;
        }
    }
    directory
}

/// The Agents of `user_id` with the keys of their AgentDocuments (`users/<user>/agents/<agent>/spec`). What cannot be
/// read (another user's Agents, for a caller that may only read its owner's) is left out.
async fn load_zone_agents(client: &crate::SystemConfigClient, user_id: &str) -> Vec<ZoneAgentSigner> {
    let entries = match client.list(&format!("users/{user_id}/agents")).await {
        Ok(entries) => entries,
        Err(crate::SystemConfigError::KeyNotFound(_)) => return Vec::new(),
        Err(err) => {
            log::debug!("signer directory: Agents of {user_id}: {err}");
            return Vec::new();
        }
    };
    let mut agents = Vec::new();
    for entry in entries {
        let Ok(agent_id) = crate::AgentId::parse(&entry) else {
            continue;
        };
        let Ok(value) = client.get(&crate::agent_spec_key(user_id, &agent_id)).await else {
            continue;
        };
        let Ok(spec) = serde_json::from_str::<crate::AgentSpec>(&value.value) else {
            continue;
        };
        if spec.agent_id != agent_id {
            continue;
        }
        if let Some(agent) = ZoneAgentSigner::of_spec(user_id, &spec) {
            agents.push(agent);
        }
    }
    agents
}

/// Fills in the key of the contact that signed, when only its DID is known, by resolving the DID (a few seconds at
/// most; a failure leaves it unknown).
pub async fn resolve_contact_key(directory: &mut SignerDirectory, signer: &PikgSignature) {
    let Some(index) = directory
        .contacts
        .iter()
        .position(|(did, key)| did == &signer.signer_did && key.is_none())
    else {
        return;
    };
    if let Some((key, _)) = resolve_signer_key(&signer.signer_did).await {
        directory.contacts[index].1 = Some(key);
    }
}

/// Whether an `aiws` package carries `html` controls, from the `aiws-manifest.json` of its `aiws` sub package.
/// A manifest that cannot be read counts as carrying them.
pub async fn aiws_has_html_controls(reader: &crate::pikg::PikgReader) -> bool {
    let manifest = match reader.read_payload_file("aiws", "aiws-manifest.json").await {
        Ok(Some(bytes)) => bytes,
        Ok(None) | Err(_) => return true,
    };
    let Ok(manifest) = serde_json::from_slice::<serde_json::Value>(&manifest) else {
        return true;
    };
    manifest
        .get("controls")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|controls| {
            controls
                .iter()
                .any(|control| control.get("kind").and_then(serde_json::Value::as_str) == Some("html"))
        })
}

/// `load_signer_directory` within a few seconds; after that, the publisher trust table only.
pub async fn signer_directory_for(installer_user_id: &str) -> SignerDirectory {
    match tokio::time::timeout(DIRECTORY_TIMEOUT, load_signer_directory(installer_user_id)).await {
        Ok(directory) => directory,
        Err(_) => {
            log::warn!("signer directory for {installer_user_id} took too long; using the publisher table only");
            SignerDirectory {
                publishers: load_publisher_table().await,
                ..Default::default()
            }
        }
    }
}

/// The security level of a package for one installer (G3, `classify_signer_resolving`) and why it is trusted.
pub async fn security_level_of(
    reader: &crate::pikg::PikgReader,
    installer_user_id: &str,
) -> (PikgSecurityLevel, Option<PikgTrustedBy>) {
    let inspection = reader.inspection();
    let Some(signer) = inspection.signature.as_ref() else {
        return (PikgSecurityLevel::Unsigned, None);
    };
    let directory = signer_directory_for(installer_user_id).await;
    classify_signer_resolving(
        Some(signer),
        &inspection.app_doc.controller.to_string(),
        directory,
    )
    .await
}

/// `assess` for an opened package: content class from the AppDoc (and the aiws manifest), security level from the
/// verified signer, risk from both, the source and the actor who installs it (`risk_level_for`).
pub async fn assess_reader(
    reader: &crate::pikg::PikgReader,
    source: PikgSourceKind,
    installer_user_id: &str,
    actor: PikgActorKind,
) -> crate::pikg::PikgResult<PikgTrust> {
    let app_doc = &reader.inspection().app_doc;
    let has_html_controls =
        app_doc.get_app_type() == AppType::Aiws && aiws_has_html_controls(reader).await;
    let (level, trusted_by) = security_level_of(reader, installer_user_id).await;
    Ok(assess(
        app_doc,
        has_html_controls,
        level,
        reader.inspection().signature.clone(),
        source,
    )
    .with_trusted_by(trusted_by)
    .for_actor(actor))
}

// ---------------------------------------------------------------------------
// Rule 4: versions
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PikgVersionDecision {
    /// Nothing with this AppId is installed.
    Install,
    /// Same version, same content (`app_doc_object_id`).
    Satisfied,
    /// Higher version.
    Upgrade,
    /// Same version, different content, allowed because it is a local development install (M1).
    DevOverwrite,
    /// The explicit “back to the previous version” (I9), the only allowed downgrade.
    RollbackToPrevious,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum PikgVersionRejection {
    SameVersionDifferentContent { version: String },
    Downgrade { installed: String, offered: String },
    InvalidVersion { version: String },
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PikgVersionRuleOptions {
    /// A local development install may overwrite the same version with new content.
    pub allow_dev_overwrite: bool,
    /// The caller asked for “back to the previous version” and `offered` is that version.
    pub rollback_to_previous: bool,
}

/// Lenient semver: `1`, `1.2` and `v1.2.3` are read as `1.0.0`, `1.2.0`, `1.2.3`.
pub fn parse_pikg_version(version: &str) -> Option<semver::Version> {
    let trimmed = version.trim().trim_start_matches('v');
    if let Ok(parsed) = semver::Version::parse(trimmed) {
        return Some(parsed);
    }
    let (core, rest) = match trimmed.find(|c| c == '-' || c == '+') {
        Some(index) => (&trimmed[..index], &trimmed[index..]),
        None => (trimmed, ""),
    };
    let parts: Vec<&str> = core.split('.').collect();
    if parts.is_empty() || parts.len() > 3 || parts.iter().any(|part| part.is_empty()) {
        return None;
    }
    let mut padded: Vec<&str> = parts.clone();
    while padded.len() < 3 {
        padded.push("0");
    }
    semver::Version::parse(&format!("{}{}", padded.join("."), rest)).ok()
}

/// `installed` is `(version, app_doc_object_id)` of what this landing side holds for the AppId.
pub fn decide_version(
    installed: Option<(&str, &str)>,
    offered_version: &str,
    offered_object_id: &str,
    options: PikgVersionRuleOptions,
) -> Result<PikgVersionDecision, PikgVersionRejection> {
    let offered = parse_pikg_version(offered_version).ok_or_else(|| {
        PikgVersionRejection::InvalidVersion {
            version: offered_version.to_string(),
        }
    })?;
    let Some((installed_version, installed_object_id)) = installed else {
        return Ok(PikgVersionDecision::Install);
    };
    let Some(current) = parse_pikg_version(installed_version) else {
        return Ok(PikgVersionDecision::Upgrade);
    };
    match offered.cmp(&current) {
        std::cmp::Ordering::Equal => {
            if installed_object_id == offered_object_id {
                Ok(PikgVersionDecision::Satisfied)
            } else if options.allow_dev_overwrite {
                Ok(PikgVersionDecision::DevOverwrite)
            } else {
                Err(PikgVersionRejection::SameVersionDifferentContent {
                    version: offered_version.to_string(),
                })
            }
        }
        std::cmp::Ordering::Greater => Ok(PikgVersionDecision::Upgrade),
        std::cmp::Ordering::Less => {
            if options.rollback_to_previous {
                Ok(PikgVersionDecision::RollbackToPrevious)
            } else {
                Err(PikgVersionRejection::Downgrade {
                    installed: installed_version.to_string(),
                    offered: offered_version.to_string(),
                })
            }
        }
    }
}

impl std::fmt::Display for PikgVersionRejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PikgVersionRejection::SameVersionDifferentContent { version } => write!(
                f,
                "version {version} is already installed with different content; publish a new version"
            ),
            PikgVersionRejection::Downgrade { installed, offered } => write!(
                f,
                "version {offered} is lower than the installed {installed}; only “back to the previous version” may go down"
            ),
            PikgVersionRejection::InvalidVersion { version } => {
                write!(f, "version `{version}` is not a semantic version")
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Rule 3: what every landing side records
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PikgSourceRecord {
    pub kind: PikgSourceKind,
    /// Who passed the package on, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub referrer: Option<String>,
    /// Which curated source it came from, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curator: Option<String>,
    /// A free-form note given with a local package (`ref`, I12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PikgInstallRecord {
    pub app_id: String,
    pub version: String,
    pub app_doc_object_id: String,
    pub pikg_digest: String,
    pub security_level: PikgSecurityLevel,
    pub risk_level: PikgRiskLevel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer_did: Option<String>,
    pub approved_by: String,
    pub approved_at: u64,
    /// The Agent (DID or AgentId) that acted for `approved_by`, when an Agent did it (rule A).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acting_agent: Option<String>,
    #[serde(default)]
    pub source: PikgSourceRecord,
    /// Same version, new content, installed as a local development overwrite (M1).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dev_overwrite: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn risk_table() {
        use PikgContentClass::*;
        use PikgRiskLevel::*;
        use PikgSecurityLevel::*;
        let local = PikgSourceKind::ZoneFile;
        assert_eq!(risk_level_of(NodeCode, Trusted, local), Medium);
        assert_eq!(risk_level_of(NodeCode, SelfSigned, local), Medium);
        assert_eq!(risk_level_of(NodeCode, Friend, local), High);
        assert_eq!(risk_level_of(NodeCode, Unsigned, local), High);
        assert_eq!(risk_level_of(SandboxedCode, Trusted, local), Low);
        assert_eq!(risk_level_of(SandboxedCode, Friend, local), Medium);
        assert_eq!(risk_level_of(AgentText, Unsigned, local), Medium);
        assert_eq!(risk_level_of(NoCode, Unsigned, PikgSourceKind::Message), Low);
        assert_eq!(risk_level_of(AgentText, Unsigned, PikgSourceKind::Message), High);
        assert_eq!(risk_level_of(AgentText, Friend, PikgSourceKind::Link), Medium);
    }

    /// Rule A with the owner's answer on declared sources: when an Agent acts, a package nobody here vouches for counts
    /// as coming from outside; one an Agent of the Zone signed is self-signed. Users' sessions are rated as before.
    #[test]
    fn an_agent_rates_unsigned_packages_as_from_outside() {
        use PikgActorKind::*;
        use PikgContentClass::*;
        use PikgRiskLevel::*;
        use PikgSecurityLevel::*;
        let local = PikgSourceKind::ZoneFile;
        assert_eq!(risk_level_for(SandboxedCode, Unsigned, local, Agent), High, "unsigned web");
        assert_eq!(risk_level_for(SandboxedCode, Unsigned, PikgSourceKind::Cli, Agent), High);
        assert_eq!(risk_level_for(SandboxedCode, Stranger, PikgSourceKind::Upload, Agent), High);
        assert_eq!(risk_level_for(AgentText, Unsigned, PikgSourceKind::Cli, Agent), High, "an unsigned skill package");
        assert_eq!(risk_level_for(SandboxedCode, SelfSigned, local, Agent), Low, "signed by an Agent of the Zone");
        assert_eq!(risk_level_for(NodeCode, SelfSigned, local, Agent), Medium);
        assert_eq!(risk_level_for(SandboxedCode, Friend, local, Agent), Medium, "a friend vouches");
        assert_eq!(risk_level_for(NoCode, Unsigned, local, Agent), Low, "no-code aiws stays low");
        assert_eq!(risk_level_for(NoCode, Stranger, PikgSourceKind::Cli, Agent), Low);
        for actor in [Admin, Cli, None] {
            assert_eq!(risk_level_for(SandboxedCode, Unsigned, local, actor), Medium, "{actor:?}");
            assert_eq!(risk_level_for(AgentText, Unsigned, PikgSourceKind::Cli, actor), Medium, "{actor:?}");
            assert_eq!(risk_level_for(SandboxedCode, Unsigned, PikgSourceKind::Link, actor), High, "{actor:?}");
            assert!(!counts_as_outside(Unsigned, local, actor));
        }
        assert!(counts_as_outside(Unsigned, local, Agent));
        assert!(!counts_as_outside(Unsigned, PikgSourceKind::Message, Agent), "already from outside");
        assert!(!counts_as_outside(SelfSigned, local, Agent));

        let unsigned = PikgTrust {
            security_level: Unsigned,
            signer: Option::None,
            content_class: SandboxedCode,
            risk_level: risk_level_of(SandboxedCode, Unsigned, local),
            source: local,
            risk_items: Vec::new(),
            trusted_by: Option::None,
            counted_as_outside: false,
        };
        assert_eq!(unsigned.risk_level, Medium);
        let by_agent = unsigned.clone().for_actor(Agent);
        assert_eq!((by_agent.risk_level, by_agent.counted_as_outside, by_agent.source), (High, true, local));
        let value = serde_json::to_value(&by_agent).unwrap();
        assert_eq!(value["counted_as_outside"], serde_json::json!(true));
        assert!(serde_json::to_value(&unsigned.clone().for_actor(Admin)).unwrap().get("counted_as_outside").is_none());
        assert_eq!(unsigned.for_actor(Admin).risk_level, Medium);
    }

    fn agent_spec(owner: &str, host: &str, seed: u8) -> crate::AgentSpec {
        use base64::Engine;
        let key = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
        let x = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(key.verifying_key().to_bytes());
        let jwk: jsonwebtoken::jwk::Jwk =
            serde_json::from_value(serde_json::json!({ "kty": "OKP", "crv": "Ed25519", "x": x })).unwrap();
        let agent_did = name_lib::DID::from_str(&format!("did:web:{host}")).unwrap();
        let agent_id = crate::AgentId::from_agent_did(&agent_did).unwrap();
        let agent_doc =
            name_lib::AgentDocument::new(agent_did.clone(), name_lib::DID::from_str(&format!("did:bns:{owner}")).unwrap(), jwk);
        let (agent_doc_object_id, _) =
            ndn_lib::build_named_object_by_json("agentdoc", &serde_json::to_value(&agent_doc).unwrap());
        let spec = crate::AgentSpec {
            schema_version: crate::AGENT_SPEC_SCHEMA_VERSION,
            agent_id: agent_id.clone(),
            agent_did: agent_did.clone(),
            agent_doc_object_id: agent_doc_object_id.clone(),
            agent_doc,
            binding: crate::AgentServiceBinding {
                schema_version: crate::AGENT_SPEC_SCHEMA_VERSION,
                agent_did,
                agent_doc_object_id,
                target_app_instance_id: crate::AppInstanceId::new(crate::AppId::parse(agent_id.as_str()).unwrap(), owner).unwrap(),
                service_name: "agent".to_string(),
                generation: 1,
            },
            permission_mode: crate::AgentPermissionMode::ReadWrite,
            generation: 1,
        };
        spec.validate().unwrap();
        spec
    }

    #[test]
    fn an_agent_of_the_zone_signs_as_self() {
        let spec = agent_spec("alice", "jarvis.alice.example.com", 11);
        let agent = ZoneAgentSigner::of_spec("alice", &spec).unwrap();
        assert_eq!(agent.did, "did:web:jarvis.alice.example.com");
        assert_eq!((agent.owner_user_id.as_str(), agent.public_key.as_str()), ("alice", ed25519_x(11).as_str()));
        assert!(ZoneAgentSigner::of_spec("bob", &spec).is_none(), "the spec is alice's");
        let mut broken = spec.clone();
        broken.generation = 0;
        assert!(ZoneAgentSigner::of_spec("alice", &broken).is_none(), "an invalid spec names no signer");

        let mut directory = SignerDirectory::default();
        let honest = signed(&agent.did, &agent.public_key);
        assert_eq!(classify_signer(Some(&honest), &directory), PikgSecurityLevel::Stranger);
        directory.agents.push(agent.clone());
        assert_eq!(classify_signer(Some(&honest), &directory), PikgSecurityLevel::SelfSigned);
        // the Agent's DID with another key, or the Agent's key under another DID, vouches for nothing
        assert_eq!(classify_signer(Some(&signed(&agent.did, &ed25519_x(12))), &directory), PikgSecurityLevel::Stranger);
        assert_eq!(classify_signer(Some(&signed("did:web:other.example.com", &agent.public_key)), &directory), PikgSecurityLevel::Stranger);
        // the risk an Agent installing what it signed sees
        assert_eq!(
            risk_level_for(PikgContentClass::SandboxedCode, PikgSecurityLevel::SelfSigned, PikgSourceKind::Cli, PikgActorKind::Agent),
            PikgRiskLevel::Low
        );
    }

    #[test]
    fn version_rule() {
        let opts = PikgVersionRuleOptions::default();
        assert_eq!(decide_version(None, "1.0", "a", opts), Ok(PikgVersionDecision::Install));
        assert_eq!(
            decide_version(Some(("1.0.0", "a")), "1.0", "a", opts),
            Ok(PikgVersionDecision::Satisfied)
        );
        assert!(decide_version(Some(("1.0.0", "a")), "1.0.0", "b", opts).is_err());
        assert_eq!(
            decide_version(
                Some(("1.0.0", "a")),
                "1.0.0",
                "b",
                PikgVersionRuleOptions {
                    allow_dev_overwrite: true,
                    ..opts
                }
            ),
            Ok(PikgVersionDecision::DevOverwrite)
        );
        assert_eq!(
            decide_version(Some(("1.0.0", "a")), "1.10.0", "b", opts),
            Ok(PikgVersionDecision::Upgrade)
        );
        assert!(decide_version(Some(("1.2.0", "a")), "1.1.9", "b", opts).is_err());
    }

    fn ed25519_x(seed: u8) -> String {
        use base64::Engine;
        let key = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(key.verifying_key().to_bytes())
    }

    fn publisher(did: &str, kid: &str, x: &str, trust: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "did": did,
            "keys": [{ "kid": kid, "jwk": { "kty": "OKP", "crv": "Ed25519", "x": x } }],
            "trust": trust,
        })
    }

    fn stored(publishers: Vec<serde_json::Value>) -> TrustDocument {
        config_feed::parse_trust_document(&serde_json::json!({ "publishers": publishers }).to_string()).unwrap()
    }

    fn table(stored: Option<&TrustDocument>) -> SignerDirectory {
        SignerDirectory {
            publishers: publisher_table(stored),
            ..Default::default()
        }
    }

    /// `(did, kid, x)` of the first official publisher.
    fn official() -> (String, String, String) {
        let entry = config_feed::default_publishers().remove(0);
        let key = &entry.keys[0];
        (entry.did.clone(), key.kid.clone(), jwk_x(&key.jwk).unwrap())
    }

    fn signed(did: &str, x: &str) -> PikgSignature {
        PikgSignature {
            signer_did: did.to_string(),
            public_key: x.to_string(),
        }
    }

    #[test]
    fn signer_classes() {
        let (k1, k2, k9) = (ed25519_x(1), ed25519_x(2), ed25519_x(9));
        let signer = signed("did:bns:alice", &k1);
        let mut directory = SignerDirectory::default();
        assert_eq!(classify_signer(None, &directory), PikgSecurityLevel::Unsigned);
        assert_eq!(classify_signer(Some(&signer), &directory), PikgSecurityLevel::Stranger);
        // a contact whose key is unknown vouches for nothing: the kid is the signer's own claim
        directory.contacts.push(("did:bns:alice".to_string(), None));
        assert_eq!(classify_signer(Some(&signer), &directory), PikgSecurityLevel::Stranger);
        directory.contacts.push(("did:bns:alice".to_string(), Some(k2.clone())));
        assert_eq!(classify_signer(Some(&signer), &directory), PikgSecurityLevel::Stranger);
        directory.contacts.push(("did:bns:alice".to_string(), Some(k1.clone())));
        assert_eq!(classify_signer(Some(&signer), &directory), PikgSecurityLevel::Friend);
        directory.zone_users.push(("did:bns:alice".to_string(), k1.clone()));
        assert_eq!(classify_signer(Some(&signer), &directory), PikgSecurityLevel::SelfSigned);
        // a trusted key under another DID does not make this DID trusted, nor the DID with another key
        directory.publishers = publisher_table(Some(&stored(vec![
            publisher("did:web:other.example", "did:web:other.example#k1", &k1, serde_json::json!({ "pikg": 50 })),
            publisher("did:bns:alice", "did:bns:alice#k9", &k9, serde_json::json!({ "pikg": 50 })),
        ])));
        assert_eq!(classify_signer(Some(&signer), &directory), PikgSecurityLevel::SelfSigned);
        directory.publishers = publisher_table(Some(&stored(vec![publisher(
            "did:bns:alice",
            "did:bns:alice#k1",
            &k1,
            serde_json::json!({ "pikg": 50 }),
        )])));
        assert_eq!(classify_signer(Some(&signer), &directory), PikgSecurityLevel::Trusted);
    }

    #[test]
    fn a_dev_did_must_carry_the_signing_key() {
        use base64::Engine;
        let key = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([7u8; 32]);
        let other = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([8u8; 32]);
        let did = format!("did:dev:{key}");
        let mut directory = SignerDirectory::default();
        directory.contacts.push((did.clone(), did_embedded_key(&did)));
        let honest = PikgSignature {
            signer_did: did.clone(),
            public_key: key.clone(),
        };
        assert_eq!(classify_signer(Some(&honest), &directory), PikgSecurityLevel::Friend);
        let forged = PikgSignature {
            signer_did: did.clone(),
            public_key: other,
        };
        directory.zone_users.push((did, forged.public_key.clone()));
        assert_eq!(classify_signer(Some(&forged), &directory), PikgSecurityLevel::Stranger);
    }

    #[test]
    fn the_default_publishers_are_trusted() {
        let (did, kid, x) = official();
        let directory = table(None);
        let (level, trusted_by) = classify_signer_with_reason(Some(&signed(&did, &x)), &directory);
        assert_eq!(level, PikgSecurityLevel::Trusted);
        assert_eq!(
            trusted_by,
            Some(PikgTrustedBy {
                via: PikgTrustBasis::PublisherTable,
                publisher: did.clone(),
                kid: Some(kid),
                origin: Some(SettingOrigin::Default),
                trust: Some(100),
                domain: Some("*".to_string()),
            })
        );
        assert!(!publisher_refuses_packages(&did, &directory));
        assert!(SignerDirectory::default().publishers.is_empty(), "no table, no trusted publisher");
        assert_eq!(
            classify_signer(Some(&signed(&did, &x)), &SignerDirectory::default()),
            PikgSecurityLevel::Stranger
        );
        assert_eq!(install_policy_for(PikgSecurityLevel::Trusted), InstallPolicy::Normal);
        assert_eq!(install_policy_for(PikgSecurityLevel::Stranger), InstallPolicy::LocalDeveloper);
    }

    #[tokio::test]
    async fn pikg_below_zero_overrides_any_domain() {
        let (did, kid, x) = official();
        let doc = stored(vec![publisher(&did, &kid, &x, serde_json::json!({ "*": 100, "pikg": -1 }))]);
        let mut directory = table(Some(&doc));
        assert!(publisher_refuses_packages(&did, &directory));
        let signer = signed(&did, &x);
        assert_eq!(classify_signer(Some(&signer), &directory), PikgSecurityLevel::Stranger);
        // the controller's resolution evidence does not override an explicit refusal
        assert_eq!(
            classify_signer_resolving(Some(&signer), &did, directory.clone()).await,
            (PikgSecurityLevel::Stranger, None)
        );
        // the signature is still classified as if the publisher were not in the table
        directory.zone_users.push((did.clone(), x.clone()));
        assert_eq!(classify_signer(Some(&signer), &directory), PikgSecurityLevel::SelfSigned);
        let stopped = table(Some(&stored(vec![publisher(&did, &kid, &x, serde_json::json!({ "*": -1 }))])));
        assert!(publisher_refuses_packages(&did, &stopped));
        assert_eq!(classify_signer(Some(&signer), &stopped), PikgSecurityLevel::Stranger);
    }

    #[test]
    fn a_key_the_publisher_does_not_list_is_not_trusted() {
        let (did, _, _) = official();
        let directory = table(None);
        assert_eq!(
            classify_signer_with_reason(Some(&signed(&did, &ed25519_x(9))), &directory),
            (PikgSecurityLevel::Stranger, None)
        );
    }

    #[test]
    fn a_system_entry_replaces_the_default() {
        let (did, _, old_x) = official();
        let new_x = ed25519_x(3);
        let new_kid = format!("{did}#pkg-2");
        let doc = stored(vec![publisher(&did, &new_kid, &new_x, serde_json::json!({ "pikg": 20 }))]);
        let directory = table(Some(&doc));
        assert_eq!(classify_signer(Some(&signed(&did, &old_x)), &directory), PikgSecurityLevel::Stranger);
        let (level, trusted_by) = classify_signer_with_reason(Some(&signed(&did, &new_x)), &directory);
        assert_eq!(level, PikgSecurityLevel::Trusted);
        let trusted_by = trusted_by.unwrap();
        assert_eq!(trusted_by.origin, Some(SettingOrigin::System));
        assert_eq!(trusted_by.kid.as_deref(), Some(new_kid.as_str()));
        assert_eq!((trusted_by.trust, trusted_by.domain.as_deref()), (Some(20), Some("pikg")));
        // the other default publisher is untouched
        let other = config_feed::default_publishers().remove(1);
        let other_x = jwk_x(&other.keys[0].jwk).unwrap();
        let (level, trusted_by) = classify_signer_with_reason(Some(&signed(&other.did, &other_x)), &directory);
        assert_eq!(level, PikgSecurityLevel::Trusted);
        assert_eq!(trusted_by.unwrap().origin, Some(SettingOrigin::Default));
    }

    #[test]
    fn pikg_above_zero_trusts_a_publisher_an_administrator_added() {
        let (acme, beta, gamma) = (ed25519_x(4), ed25519_x(5), ed25519_x(6));
        let doc = stored(vec![
            publisher("did:web:acme.example", "did:web:acme.example#pkg", &acme, serde_json::json!({ "pikg": 50 })),
            publisher("did:web:beta.example", "did:web:beta.example#feed", &beta, serde_json::json!({ "aicc": 50 })),
            publisher("did:web:gamma.example", "did:web:gamma.example#pkg", &gamma, serde_json::json!({ "*": 100, "pikg": 0 })),
        ]);
        let directory = table(Some(&doc));
        let (level, trusted_by) = classify_signer_with_reason(Some(&signed("did:web:acme.example", &acme)), &directory);
        assert_eq!(level, PikgSecurityLevel::Trusted);
        let trusted_by = trusted_by.unwrap();
        assert_eq!(trusted_by.publisher, "did:web:acme.example");
        assert_eq!(trusted_by.origin, Some(SettingOrigin::System));
        assert_eq!((trusted_by.trust, trusted_by.domain.as_deref()), (Some(50), Some("pikg")));
        // trust for another domain only, or exactly 0 for pikg, is not trust in packages
        assert_eq!(classify_signer(Some(&signed("did:web:beta.example", &beta)), &directory), PikgSecurityLevel::Stranger);
        assert!(!publisher_refuses_packages("did:web:beta.example", &directory));
        assert_eq!(classify_signer(Some(&signed("did:web:gamma.example", &gamma)), &directory), PikgSecurityLevel::Stranger);
        assert!(!publisher_refuses_packages("did:web:gamma.example", &directory));
    }

    #[test]
    fn trusted_by_travels_only_with_trusted() {
        let (did, kid, x) = official();
        let reason = PikgTrustedBy {
            via: PikgTrustBasis::PublisherTable,
            publisher: did.clone(),
            kid: Some(kid.clone()),
            origin: Some(SettingOrigin::Default),
            trust: Some(100),
            domain: Some("*".to_string()),
        };
        let trust = |level| PikgTrust {
            security_level: level,
            signer: Some(signed(&did, &x)),
            content_class: PikgContentClass::AgentText,
            risk_level: PikgRiskLevel::Low,
            source: PikgSourceKind::ZoneFile,
            risk_items: Vec::new(),
            trusted_by: None,
            counted_as_outside: false,
        };
        assert!(trust(PikgSecurityLevel::Stranger).with_trusted_by(Some(reason.clone())).trusted_by.is_none());
        let trusted = trust(PikgSecurityLevel::Trusted).with_trusted_by(Some(reason));
        let value = serde_json::to_value(&trusted).unwrap();
        assert_eq!(
            value["trusted_by"],
            serde_json::json!({ "via": "publisher_table", "publisher": did, "kid": kid, "origin": "default", "trust": 100, "domain": "*" })
        );
        let mut older = value.clone();
        older.as_object_mut().unwrap().remove("trusted_by");
        assert_eq!(serde_json::from_value::<PikgTrust>(older).unwrap().trusted_by, None);
    }
}
