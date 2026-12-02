//! What every landing side of a pikg shares (doc/pikg/types.md): the security level (who signed it),
//! the content class (what kind of code it carries), the risk level computed from both plus the
//! source, the version rule (rule 4) and the minimum record fields (rule 3).

use serde::{Deserialize, Serialize};

use crate::app_doc::{AppDoc, AppType};
use crate::app_install::InstallPolicy;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PikgSecurityLevel {
    /// Shipped with the system or preinstalled; not assessed by the table.
    System,
    /// Verified signature by the AppDoc controller whose DID has authoritative resolution evidence,
    /// or by a built-in publisher.
    Trusted,
    /// Verified signature by one of the installer's contacts.
    Friend,
    /// Verified signature by a user of this Zone.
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
}

pub fn content_class_of(app_type: AppType, has_html_controls: bool) -> PikgContentClass {
    match app_type {
        AppType::AppService | AppType::Agent | AppType::ExtTools | AppType::Service => {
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

/// The risk table (doc/pikg/types.md): content class × security level, then one step up for an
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
    }
}

/// Facts the signer is classified against (G3). Loaded per installation by the landing side
/// (`load_signer_directory`). A DID only counts together with its key: the `kid` of an `APPDOC.jwt` is the signer's
/// own claim, so a DID with an unknown key vouches for nothing.
#[derive(Clone, Debug, Default)]
pub struct SignerDirectory {
    /// `(user DID, Ed25519 public key x)` of every user of this Zone.
    pub zone_users: Vec<(String, String)>,
    /// `(contact DID, public key x when known)` of the installer's contacts; an unknown key does not match.
    pub contacts: Vec<(String, Option<String>)>,
    /// `(DID, public key x)` of built-in publishers, plus controllers with authoritative evidence.
    pub trusted: Vec<(String, String)>,
}

impl SignerDirectory {
    /// Only the built-in publishers.
    pub fn builtin() -> Self {
        Self {
            trusted: BUILTIN_PUBLISHERS
                .iter()
                .map(|(did, key)| (did.to_string(), key.to_string()))
                .collect(),
            ..Default::default()
        }
    }
}

/// The publisher DIDs and keys BuckyOS ships as built in (the official publishers of `config_feed`'s
/// `official-publishers.json`).
pub const BUILTIN_PUBLISHERS: [(&str, &str); 2] = [
    ("did:web:buckyos.org", "NxTrai9UVAy-aWHCMBOIFd5PZtRtBsT1dtUKsd6XnqY"),
    ("did:bns:buckyos", "my7IdXdpVx4XnXO7DHOWJt0czWPuhxW8SbghpeQ9N-w"),
];

/// The key a `did:dev:<x>` carries in its id.
fn did_embedded_key(did: &str) -> Option<String> {
    use base64::Engine;
    let did = name_lib::DID::from_str(did).ok()?;
    let key = did.get_ed25519_auth_key()?;
    Some(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(key))
}

pub fn classify_signer(signer: Option<&PikgSignature>, directory: &SignerDirectory) -> PikgSecurityLevel {
    let Some(signer) = signer else {
        return PikgSecurityLevel::Unsigned;
    };
    if did_embedded_key(&signer.signer_did).is_some_and(|key| key != signer.public_key) {
        return PikgSecurityLevel::Stranger;
    }
    let is = |did: &str, key: &str| did == signer.signer_did && key == signer.public_key;
    if directory.trusted.iter().any(|(did, key)| is(did, key)) {
        return PikgSecurityLevel::Trusted;
    }
    if directory.zone_users.iter().any(|(did, key)| is(did, key)) {
        return PikgSecurityLevel::SelfSigned;
    }
    if directory
        .contacts
        .iter()
        .any(|(did, key)| key.as_deref().is_some_and(|key| is(did, key)))
    {
        return PikgSecurityLevel::Friend;
    }
    PikgSecurityLevel::Stranger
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

/// Loads what `classify_signer` needs for one installer: this Zone's users (and its owner) with their keys, the
/// installer's contacts (keys known without the network only for `did:dev`), and the built-in publishers. Whatever
/// cannot be read is left out, which only lowers the level a signer gets.
pub async fn load_signer_directory(installer_user_id: &str) -> SignerDirectory {
    let mut directory = SignerDirectory::builtin();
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

/// The security level of a package for one installer (G3): the verified signer classified against the Zone's users,
/// the installer's contacts and the built-in publishers; a signer who is the AppDoc controller and whose DID resolves
/// with authoritative evidence to the signing key is trusted too.
pub async fn security_level_of(
    reader: &crate::pikg::PikgReader,
    installer_user_id: &str,
) -> PikgSecurityLevel {
    let inspection = reader.inspection();
    let Some(signer) = inspection.signature.as_ref() else {
        return PikgSecurityLevel::Unsigned;
    };
    let mut directory = match tokio::time::timeout(
        DIRECTORY_TIMEOUT,
        load_signer_directory(installer_user_id),
    )
    .await
    {
        Ok(directory) => directory,
        Err(_) => {
            log::warn!("signer directory for {installer_user_id} took too long; using the built-in publishers only");
            SignerDirectory::builtin()
        }
    };
    resolve_contact_key(&mut directory, signer).await;
    let level = classify_signer(Some(signer), &directory);
    if level != PikgSecurityLevel::Trusted
        && inspection.app_doc.controller.to_string() == signer.signer_did
    {
        if let Some((key, true)) = resolve_signer_key(&signer.signer_did).await {
            if key == signer.public_key {
                return PikgSecurityLevel::Trusted;
            }
        }
    }
    level
}

/// `assess` for an opened package: content class from the AppDoc (and the aiws manifest), security level from the
/// verified signer, risk from both and the source.
pub async fn assess_reader(
    reader: &crate::pikg::PikgReader,
    source: PikgSourceKind,
    installer_user_id: &str,
) -> crate::pikg::PikgResult<PikgTrust> {
    let app_doc = &reader.inspection().app_doc;
    let has_html_controls =
        app_doc.get_app_type() == AppType::Aiws && aiws_has_html_controls(reader).await;
    let level = security_level_of(reader, installer_user_id).await;
    Ok(assess(
        app_doc,
        has_html_controls,
        level,
        reader.inspection().signature.clone(),
        source,
    ))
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

    #[test]
    fn signer_classes() {
        let signer = PikgSignature {
            signer_did: "did:bns:alice".to_string(),
            public_key: "k1".to_string(),
        };
        let mut directory = SignerDirectory::default();
        assert_eq!(classify_signer(None, &directory), PikgSecurityLevel::Unsigned);
        assert_eq!(classify_signer(Some(&signer), &directory), PikgSecurityLevel::Stranger);
        // a contact whose key is unknown vouches for nothing: the kid is the signer's own claim
        directory.contacts.push(("did:bns:alice".to_string(), None));
        assert_eq!(classify_signer(Some(&signer), &directory), PikgSecurityLevel::Stranger);
        directory.contacts.push(("did:bns:alice".to_string(), Some("k2".to_string())));
        assert_eq!(classify_signer(Some(&signer), &directory), PikgSecurityLevel::Stranger);
        directory.contacts.push(("did:bns:alice".to_string(), Some("k1".to_string())));
        assert_eq!(classify_signer(Some(&signer), &directory), PikgSecurityLevel::Friend);
        directory
            .zone_users
            .push(("did:bns:alice".to_string(), "k1".to_string()));
        assert_eq!(classify_signer(Some(&signer), &directory), PikgSecurityLevel::SelfSigned);
        // a trusted key under another DID does not make this DID trusted, nor the DID with another key
        directory
            .trusted
            .push(("did:bns:buckyos".to_string(), "k1".to_string()));
        directory
            .trusted
            .push(("did:bns:alice".to_string(), "k9".to_string()));
        assert_eq!(classify_signer(Some(&signer), &directory), PikgSecurityLevel::SelfSigned);
        directory
            .trusted
            .push(("did:bns:alice".to_string(), "k1".to_string()));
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
    fn built_in_publishers_are_trusted() {
        let directory = SignerDirectory::builtin();
        let (did, key) = BUILTIN_PUBLISHERS[1];
        let signer = PikgSignature {
            signer_did: did.to_string(),
            public_key: key.to_string(),
        };
        assert_eq!(classify_signer(Some(&signer), &directory), PikgSecurityLevel::Trusted);
        assert_eq!(install_policy_for(PikgSecurityLevel::Trusted), InstallPolicy::Normal);
        assert_eq!(install_policy_for(PikgSecurityLevel::Stranger), InstallPolicy::LocalDeveloper);
    }
}
