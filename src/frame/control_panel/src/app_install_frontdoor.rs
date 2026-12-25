//! The front door of every package (design/pikg/types.md): who may install (§3.7, I4), the security and risk levels
//! (rule 6, §3.13), the version rule (rule 4), the record (rule 3), and what `apps.inspect` adds so the installer
//! dialog can show any type of package before it is routed to its landing side.

use crate::app_installer::AppSubmitOrigin;
use crate::pikg::PikgReader;
use crate::{ControlPanelServer, RpcAuthPrincipal};
use ::kRPC::{RPCErrors, RPCRequest};
use buckyos_api::pikg_trust::{
    assess, classify_signer_resolving, decide_version, install_policy_for, PikgInstallRecord, PikgRiskLevel,
    PikgSecurityLevel, PikgSourceKind, PikgSourceRecord, PikgTrust, PikgVersionDecision,
    PikgVersionRejection, PikgVersionRuleOptions, SignerDirectory,
};
use buckyos_api::{
    get_buckyos_api_runtime, AgentId, AgentPermissionMode, AppDoc, AppId, AppInstanceId, AppType,
    InstallInspection, InstallPolicy, PikgActorKind, PikgApprover, PikgInspectActor, TokenPrincipalKind,
    InstallSource, PikgHighRiskParams, PikgInspectSummary, PikgInstalledVersion, PikgLanding,
    PikgLandingKind, PikgPackageCheck, PikgSizeCheck, PikgStagingPurpose, PikgStandardCheck,
    SystemConfigError, AIWS_SUB_PKG, PIKG_BLOCKER_ADMIN_REQUIRED, PIKG_BLOCKER_PACKAGE_CHECK_FAILED,
    PIKG_BLOCKER_PASSWORD_REQUIRED, PIKG_BLOCKER_SESSION_NOT_ALLOWED, PIKG_BLOCKER_SIZE_EXCEEDED,
    PIKG_BLOCKER_VERSION_REJECTED,
};
use buckyos_kit::buckyos_get_unix_timestamp;
use ndn_lib::ObjId;
use serde_json::Value;
use std::sync::Arc;

const AIWS_MANIFEST: &str = "aiws-manifest.json";
const GARDEN_FILE: &str = "garden.json";

fn denied(code: &str, message: &str) -> RPCErrors {
    RPCErrors::NoPermission(format!("[install:{code}] {message}"))
}

/// The command line's session: opened with the user's private key and never refreshed, so it stands where the
/// Desktop asks for a sudo password.
pub(crate) fn is_cli_user_session(principal: &RpcAuthPrincipal) -> bool {
    buckyos_api::is_user_cli_session(
        principal.is_user_session && !principal.is_restricted(),
        &principal.authenticated_app_id,
        principal.session.auth_method,
    )
}

/// The Agent a session acts as (rule A), as its DID: an Agent's own session, or the App session of its runtime
/// (`app:<agent_id>@<owner>`).
pub(crate) fn session_agent(principal: &RpcAuthPrincipal) -> Option<String> {
    match principal.principal_kind {
        TokenPrincipalKind::Agent => Some(principal.username.clone()),
        TokenPrincipalKind::App if principal.agent_permission_mode.is_some() => Some(
            principal
                .authenticated_app_id
                .strip_prefix("app:")
                .and_then(|instance| instance.parse::<AppInstanceId>().ok())
                .and_then(|instance| AgentId::parse(instance.app_id().as_str()).ok())
                .map(|id| id.agent_did().to_string())
                .unwrap_or_else(|| principal.authenticated_app_id.clone()),
        ),
        _ => None,
    }
}

/// The kind of actor a session is to the risk table (rule A, `pikg_trust::risk_level_for`): what matters is whether an
/// Agent acts, so this never fails; whether the actor may act is `require_package_actor`'s.
pub(crate) fn actor_kind(principal: &RpcAuthPrincipal) -> PikgActorKind {
    if session_agent(principal).is_some() {
        PikgActorKind::Agent
    } else if is_cli_user_session(principal) {
        PikgActorKind::Cli
    } else if principal.is_control_panel_session && principal.user_type.is_privileged() {
        PikgActorKind::Admin
    } else {
        PikgActorKind::None
    }
}

/// A refusal of an Agent's install of a package nobody here signed gets the way out: the Agent signs what it built.
pub(crate) fn with_signing_hint(error: RPCErrors, trust: &PikgTrust) -> RPCErrors {
    match error {
        RPCErrors::NoPermission(message)
            if trust.counted_as_outside && message.starts_with("[install:password_required]") =>
        {
            RPCErrors::NoPermission(format!("{message}. {SIGNING_HINT}"))
        }
        other => other,
    }
}

/// What an Agent reads when a package it installs counts as coming from outside.
pub(crate) const SIGNING_HINT: &str = "Nobody this Zone knows signed it, so a package an Agent installs counts as coming from outside (a message or a link). If you built it, sign it first (`buckyos pikg sign <pikg>`: an Agent signs with its own key) and install the signed file";

/// Who changes installed packages (rule A) and in whose name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PackageActor {
    pub kind: PikgActorKind,
    /// The record's `approved_by`: the caller, or the Agent's owner.
    pub owner_user_id: String,
    /// The Agent (its DID) when an Agent acted for its owner.
    pub acting_agent: Option<String>,
}

impl PackageActor {
    pub(crate) fn approver(&self) -> PikgApprover {
        PikgApprover {
            approved_by: self.owner_user_id.clone(),
            acting_agent: self.acting_agent.clone(),
        }
    }
}

/// What an Agent cannot do without its owner's password (rule A).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentGate {
    /// Nothing is committed yet (staging, inspecting, planning, a task that waits for approval), or the level is
    /// checked once it is known.
    Open,
    /// A change to a package of this risk level: `high` needs the owner's password.
    Risk(PikgRiskLevel),
    /// A change that always needs the owner's password; the text says what it is.
    Password(&'static str),
}

/// A package action as rule A sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PackageChange {
    /// A Control Panel session must be a sudo session.
    pub sudo: bool,
    pub agent: AgentGate,
}

impl PackageChange {
    /// Staging, inspecting, planning, listing, a task that waits for approval.
    pub(crate) const PLAN: Self = Self { sudo: false, agent: AgentGate::Open };
    /// The first check of a committing call, before the package's risk level is known.
    pub(crate) const COMMIT: Self = Self { sudo: true, agent: AgentGate::Open };

    /// Committing a change to a package of `risk`.
    pub(crate) fn commit(risk: PikgRiskLevel) -> Self {
        Self { sudo: true, agent: AgentGate::Risk(risk) }
    }

    /// Committing a change to an installed package by the risk level recorded when it was installed; without a
    /// record, as high.
    pub(crate) fn recorded(record: Option<&PikgInstallRecord>) -> Self {
        Self::commit(recorded_risk(record))
    }

    /// The same change where a Control Panel session needs no sudo.
    pub(crate) fn without_sudo(self) -> Self {
        Self { sudo: false, ..self }
    }
}

/// The risk level an installation recorded (rule 3); without a record, high.
pub(crate) fn recorded_risk(record: Option<&PikgInstallRecord>) -> PikgRiskLevel {
    record.map(|record| record.risk_level).unwrap_or(PikgRiskLevel::High)
}

/// The higher of two risk levels.
pub(crate) fn higher_risk(a: PikgRiskLevel, b: PikgRiskLevel) -> PikgRiskLevel {
    let rank = |level| match level {
        PikgRiskLevel::Low => 0,
        PikgRiskLevel::Medium => 1,
        PikgRiskLevel::High => 2,
    };
    if rank(b) > rank(a) {
        b
    } else {
        a
    }
}

/// Rule A — who may change installed packages (install, upgrade, roll back, reconfigure, uninstall, publish,
/// unpublish, import, enable, Agent templates):
/// - a Zone administrator's Control Panel session, a sudo session when the change needs it (`change.sudo`);
/// - a Zone administrator's command line (it counts as sudo);
/// - a read-write Agent of a Zone administrator, acting for its owner without a password, unless the package is
///   high risk or the change always needs the password; then its owner confirms it (installer dialog, command line).
///
/// Read-only Agents never. Errors carry `[install:admin_required]`, `[install:session_not_allowed]`,
/// `[install:sudo_required]` or `[install:password_required]`.
pub(crate) fn require_package_actor(
    principal: &RpcAuthPrincipal,
    change: PackageChange,
) -> Result<PackageActor, RPCErrors> {
    if !principal.user_type.is_privileged() {
        return Err(denied(
            "admin_required",
            "only a Zone administrator, or an administrator's Agent, installs, upgrades, removes or publishes packages",
        ));
    }
    if principal.is_restricted() {
        return Err(denied(
            "session_not_allowed",
            "installing needs the administrator's own sign-in (Control Panel, or the command line with their password or private key) or one of the administrator's Agents",
        ));
    }
    let owner = principal.owner_user_id.as_str();
    if let Some(agent) = session_agent(principal) {
        agent_gate(principal, &agent, change.agent)?;
        return Ok(PackageActor {
            kind: PikgActorKind::Agent,
            owner_user_id: owner.to_string(),
            acting_agent: Some(agent),
        });
    }
    let cli = is_cli_user_session(principal);
    if !(principal.is_control_panel_session || cli) {
        return Err(denied(
            "session_not_allowed",
            "installing needs the administrator's own sign-in (Control Panel, or the command line with their password or private key) or one of the administrator's Agents",
        ));
    }
    if change.sudo && !cli && !principal.session.is_sudo {
        return Err(denied(
            "sudo_required",
            "confirm with your password (sudo) to change what is installed",
        ));
    }
    Ok(PackageActor {
        kind: if cli { PikgActorKind::Cli } else { PikgActorKind::Admin },
        owner_user_id: owner.to_string(),
        acting_agent: None,
    })
}

/// Rule A's limits of an Agent's session: read-write only, and its owner's password for what `gate` says.
fn agent_gate(principal: &RpcAuthPrincipal, agent: &str, gate: AgentGate) -> Result<(), RPCErrors> {
    let owner = principal.owner_user_id.as_str();
    if principal.agent_permission_mode != Some(AgentPermissionMode::ReadWrite) {
        return Err(denied(
            "session_not_allowed",
            &format!(
                "the read-only Agent {agent} cannot change installed packages: {owner}, or one of {owner}'s read-write Agents, does it for it"
            ),
        ));
    }
    let needs_password = match gate {
        AgentGate::Open => None,
        AgentGate::Risk(PikgRiskLevel::High) => Some("a high-risk package"),
        AgentGate::Risk(_) => None,
        AgentGate::Password(what) => Some(what),
    };
    match needs_password {
        Some(what) => Err(denied(
            "password_required",
            &format!(
                "{what} needs {owner}'s password: ask {owner} to confirm it in the installer dialog or with the command line"
            ),
        )),
        None => Ok(()),
    }
}

/// Rule A's Agent limits alone, for a package change every owner makes to their own Agents (moving an Agent to an
/// installed template version): nothing for a user's session; for an Agent's, read-write and not `high`.
pub(crate) fn require_agent_risk(principal: &RpcAuthPrincipal, risk: PikgRiskLevel) -> Result<(), RPCErrors> {
    match session_agent(principal) {
        Some(agent) => agent_gate(principal, &agent, AgentGate::Risk(risk)),
        None => Ok(()),
    }
}

/// `apps.inspect` `actor`: who would install a package of `risk`, and whether they may go ahead without a password.
pub(crate) fn inspect_actor(principal: &RpcAuthPrincipal, risk: PikgRiskLevel) -> PikgInspectActor {
    let (kind, needs_password, acting_agent) = match require_package_actor(principal, PackageChange::PLAN) {
        Ok(actor) => {
            let needs_password = match actor.kind {
                PikgActorKind::Admin => !principal.session.is_sudo,
                PikgActorKind::Agent => risk == PikgRiskLevel::High,
                PikgActorKind::Cli | PikgActorKind::None => false,
            };
            (actor.kind, needs_password, actor.acting_agent)
        }
        Err(_) => (PikgActorKind::None, false, None),
    };
    PikgInspectActor {
        kind,
        needs_password,
        owner_user_id: principal.owner_user_id.clone(),
        acting_agent,
    }
}

/// Why the caller cannot install the package whatever they confirm. A password a Control Panel session can still
/// ask for is not such a reason (`actor.needs_password` says it).
fn actor_blocker(principal: &RpcAuthPrincipal, actor: &PikgInspectActor) -> Option<&'static str> {
    if !principal.user_type.is_privileged() {
        return Some(PIKG_BLOCKER_ADMIN_REQUIRED);
    }
    match actor.kind {
        PikgActorKind::None => Some(PIKG_BLOCKER_SESSION_NOT_ALLOWED),
        PikgActorKind::Agent if actor.needs_password => Some(PIKG_BLOCKER_PASSWORD_REQUIRED),
        _ => None,
    }
}

/// The package methods an Agent's own session (`TokenPrincipalKind::Agent`) calls as its owner with its permission
/// mode (rule A), besides `owner.*`.
pub(crate) fn is_package_method(method: &str) -> bool {
    matches!(
        method,
        "app.publish"
            | "apps.list"
            | "apps.details"
            | "apps.status"
            | "apps.inspect"
            | "apps.plan.recompute"
            | "apps.submit"
            | "apps.upgrade"
            | "apps.upgrade.check"
            | "apps.rollback"
            | "apps.reconfigure"
            | "apps.uninstall"
            | "agent.list_templates"
            | crate::agent_signing::SIGN_APP_DOC_METHOD
    ) || ["apps.staging.", "apps.install.", "apps.shelf.", "ext_tools.", "agent.template."]
        .iter()
        .any(|prefix| method.starts_with(prefix))
}

/// The levels of a plan resolved from an identifier (no package in hand): trusted when the resolver's evidence is
/// anchored, otherwise as unsigned.
pub(crate) fn identifier_trust(plan: &buckyos_api::InstallPlan, source: PikgSourceKind) -> PikgTrust {
    // a model App's AppDoc is vouched for by the signed `local-models` feed
    if let Some(trusted_by) = crate::model_apps::feed_trusted_by(&plan.app.did, &plan.app.object_id) {
        return assess(&plan.app_doc, false, PikgSecurityLevel::Trusted, None, source)
            .with_trusted_by(Some(trusted_by));
    }
    let anchored = matches!(plan.resolution.evidence, Some(buckyos_api::DidEvidenceLevel::Anchored));
    let level = if anchored {
        PikgSecurityLevel::Trusted
    } else {
        PikgSecurityLevel::Unsigned
    };
    assess(&plan.app_doc, false, level, None, source).with_trusted_by(anchored.then(|| {
        buckyos_api::pikg_trust::PikgTrustedBy {
            via: buckyos_api::pikg_trust::PikgTrustBasis::Resolution,
            publisher: plan.resolution.app_did.to_string(),
            kid: None,
            origin: None,
            trust: None,
            domain: None,
        }
    }))
}

/// The risk level of an install or upgrade task as it waits for approval or a retry, for the actor who approves or
/// retries it: the levels the front door assessed when it was submitted, or, for a task planned from an identifier
/// (`apps.upgrade`), its plan's.
pub(crate) fn task_risk(status: &buckyos_api::AppInstallStatusSnapshot, actor: PikgActorKind) -> PikgRiskLevel {
    match (&status.trust, &status.plan) {
        (Some(trust), _) => trust.clone().for_actor(actor).risk_level,
        (None, Some(plan)) => identifier_trust(plan, PikgSourceKind::Link).for_actor(actor).risk_level,
        (None, None) => PikgRiskLevel::High,
    }
}

/// What the front door knows about one package before it inspects it.
pub(crate) struct PackageFacts {
    pub trust: PikgTrust,
    pub policy: InstallPolicy,
    pub source: PikgSourceRecord,
    pub size: Option<u64>,
    pub reader: Option<Arc<PikgReader>>,
    /// The command line asked for a local development install (`--policy local-developer`): rule 4 lets it
    /// overwrite the same version with new content and the record says so (M1).
    pub dev_install: bool,
}

impl PackageFacts {
    pub(crate) fn version_options(&self, origin: AppSubmitOrigin) -> PikgVersionRuleOptions {
        PikgVersionRuleOptions {
            allow_dev_overwrite: self.dev_install,
            rollback_to_previous: origin == AppSubmitOrigin::Rollback,
        }
    }

    /// Identifier sources carry no package: the level follows the resolver evidence of the plan.
    pub(crate) fn settle_identifier_trust(&mut self, inspection: &InstallInspection) {
        if self.reader.is_some() || self.trust.security_level == PikgSecurityLevel::System {
            return;
        }
        self.trust = identifier_trust(&inspection.plan, self.source.kind);
    }

    /// The record of rule 3 for an approved installation.
    pub(crate) fn record(
        &self,
        inspection: &InstallInspection,
        approver: &PikgApprover,
        decision: Option<PikgVersionDecision>,
    ) -> PikgInstallRecord {
        let plan = &inspection.plan;
        let pikg_digest = match &plan.source_identity {
            buckyos_api::InstallSourceIdentity::Pikg { pikg_digest, .. } => pikg_digest.clone(),
            buckyos_api::InstallSourceIdentity::Catalog { .. } => String::new(),
        };
        PikgInstallRecord {
            app_id: plan.app_instance_id.app_id().to_string(),
            version: plan.app.version.clone(),
            app_doc_object_id: plan.app.object_id.to_string(),
            pikg_digest,
            security_level: self.trust.security_level,
            risk_level: self.trust.risk_level,
            signer_did: self.trust.signer.as_ref().map(|s| s.signer_did.clone()),
            approved_by: approver.approved_by.clone(),
            approved_at: buckyos_get_unix_timestamp(),
            acting_agent: approver.acting_agent.clone(),
            source: self.source.clone(),
            dev_overwrite: decision == Some(PikgVersionDecision::DevOverwrite),
        }
    }
}

/// An `aiws` package carries code that runs in the browser when it has `html` controls. A payload this reader
/// cannot open counts as having them.
pub(crate) async fn has_html_controls(reader: &PikgReader) -> bool {
    if reader.inspection().app_doc.get_app_type() != AppType::Aiws {
        return false;
    }
    match reader.read_payload_file(AIWS_SUB_PKG, AIWS_MANIFEST).await {
        Ok(Some(bytes)) => serde_json::from_slice::<Value>(&bytes)
            .ok()
            .map(|manifest| {
                manifest
                    .get("controls")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .any(|control| control.get("kind").and_then(Value::as_str) == Some("html"))
            })
            .unwrap_or(true),
        _ => true,
    }
}

/// Who the signer is, as the installer knows them (G3): the publisher trust table, the Zone's users and their Agents,
/// the installer's contacts.
async fn signer_directory(installer_user_id: &str) -> SignerDirectory {
    buckyos_api::pikg_trust::signer_directory_for(installer_user_id).await
}

const GARDEN_SCHEMA: &str = "buckyos.garden/1";
const PAPER_ISSUE_ROLES: &[&str] = &["hd", "lead", "s1-title", "s1-i1", "analysis"];
const PAPER_LIVING_ROLES: &[&str] = &["hd", "latest", "u1-title", "u1-i1"];

/// N7 (design/pikg/types.md §9): the minimal detector of each standard a package declares, and of each standard whose
/// required things a package carries without declaring it (`declared: false`). Detectors report; they never block.
pub(crate) async fn detect_standards(reader: Option<&PikgReader>, app_doc: &AppDoc) -> Vec<PikgStandardCheck> {
    let mut standards = Vec::new();
    let garden_declared = app_doc._base.categories.iter().any(|category| category == "garden");
    if app_doc.get_app_type() == AppType::Web || garden_declared {
        let garden_file = match (reader, app_doc.pkg_list.web.is_some()) {
            (Some(reader), true) => reader
                .read_payload_file("web", GARDEN_FILE)
                .await
                .ok()
                .flatten()
                .map(|bytes| serde_json::from_slice::<Value>(&bytes).ok()),
            _ => None,
        };
        let mut missing = Vec::new();
        match &garden_file {
            None => missing.push(format!("web/{GARDEN_FILE}")),
            Some(value) => {
                if value.as_ref().and_then(|v| v.get("schema")).and_then(Value::as_str) != Some(GARDEN_SCHEMA) {
                    missing.push(format!("web/{GARDEN_FILE}.schema"));
                }
            }
        }
        if garden_declared || garden_file.is_some() {
            standards.push(PikgStandardCheck {
                standard: "garden".to_string(),
                declared: garden_declared,
                missing,
                subject: None,
            });
        }
    }
    if app_doc.get_app_type() == AppType::Aiws {
        let manifest = match reader {
            Some(reader) => reader
                .read_payload_file(AIWS_SUB_PKG, AIWS_MANIFEST)
                .await
                .ok()
                .flatten()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok()),
            None => None,
        };
        let templates = manifest
            .as_ref()
            .and_then(|manifest| manifest.get("workspace_templates"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for template in &templates {
            let declared = template.get("category").and_then(Value::as_str) == Some("paper");
            let meta = template.get("meta");
            let field = |name: &str| meta.and_then(|meta| meta.get(name)).and_then(Value::as_str);
            if !declared && field("kind") != Some("reading") {
                continue;
            }
            let mut missing = Vec::new();
            if field("kind") != Some("reading") {
                missing.push("meta.kind".to_string());
            }
            let roles: &[&str] = match field("mode") {
                Some("issue") => PAPER_ISSUE_ROLES,
                Some("living") => PAPER_LIVING_ROLES,
                _ => {
                    missing.push("meta.mode".to_string());
                    &[]
                }
            };
            let declared_roles = meta.and_then(|meta| meta.get("roles")).and_then(Value::as_object);
            for role in roles {
                if !declared_roles.is_some_and(|map| map.contains_key(*role)) {
                    missing.push(format!("meta.roles.{role}"));
                }
            }
            standards.push(PikgStandardCheck {
                standard: "paper".to_string(),
                declared,
                missing,
                subject: template
                    .get("id")
                    .or_else(|| template.get("name"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
            });
        }
    }
    standards
}

fn parse_policy(raw: &str) -> Result<InstallPolicy, RPCErrors> {
    Ok(match raw {
        "STRICT_PUBLIC" => InstallPolicy::StrictPublic,
        "NORMAL" => InstallPolicy::Normal,
        "TRUSTED_SHARE" => InstallPolicy::TrustedShare,
        "LOCAL_DEVELOPER" => InstallPolicy::LocalDeveloper,
        "SYSTEM_INTERNAL" => InstallPolicy::SystemInternal,
        other => {
            return Err(RPCErrors::ParseRequestError(format!(
                "unknown install policy `{other}`"
            )))
        }
    })
}

impl ControlPanelServer {
    /// `options.policy` the caller asked for: only an administrator's command line chooses it, for debugging (S5);
    /// anyone else is refused instead of installing by another policy than they named.
    pub(crate) fn requested_policy(
        req: &RPCRequest,
        principal: &RpcAuthPrincipal,
    ) -> Result<Option<InstallPolicy>, RPCErrors> {
        let raw = req
            .params
            .get("options")
            .and_then(|options| options.get("policy"))
            .filter(|policy| !policy.is_null());
        let Some(raw) = raw else {
            return Ok(None);
        };
        let policy = parse_policy(raw.as_str().ok_or_else(|| {
            RPCErrors::ParseRequestError("options.policy must be a string".to_string())
        })?)?;
        if policy == InstallPolicy::SystemInternal {
            return Err(RPCErrors::ReasonError(
                "SYSTEM_INTERNAL is the system's own install policy".to_string(),
            ));
        }
        if !(is_cli_user_session(principal) && principal.user_type.is_privileged()) {
            return Err(denied(
                "policy_not_allowed",
                "only an administrator's command line signed in with their private key chooses the install policy; without one the package's signature decides it",
            ));
        }
        Ok(Some(policy))
    }

    /// The levels and the install policy of the package a request names (S5, rule 6). Internal installs
    /// (pre-installed packages, Agent runtimes) are the system's.
    pub(crate) async fn package_facts(
        &self,
        req: &RPCRequest,
        principal: &RpcAuthPrincipal,
        origin: AppSubmitOrigin,
    ) -> Result<PackageFacts, RPCErrors> {
        let internal = matches!(
            origin,
            AppSubmitOrigin::Preinstall | AppSubmitOrigin::AgentRuntime
        );
        let requested = if internal {
            None
        } else {
            Self::requested_policy(req, principal)?
        };
        match Self::parse_install_source(req)? {
            InstallSource::LocalPikg { staging_handle } => {
                let runtime = get_buckyos_api_runtime()?;
                let (metadata, obj_id) = self
                    .staging_store
                    .resolve(
                        &staging_handle,
                        &principal.username,
                        &principal.authenticated_app_id,
                        &runtime.zone_id,
                        PikgStagingPurpose::Inspect,
                        None,
                    )
                    .await?;
                let reader = self
                    .staging_store
                    .shared_reader(&obj_id, &metadata.pikg_digest)
                    .await?;
                let signature = reader.inspection().signature.clone();
                let (level, trusted_by, source) = if internal {
                    (
                        PikgSecurityLevel::System,
                        None,
                        PikgSourceRecord {
                            kind: PikgSourceKind::System,
                            ..Default::default()
                        },
                    )
                } else {
                    let (level, trusted_by) = match signature.as_ref() {
                        Some(signature) => {
                            classify_signer_resolving(
                                Some(signature),
                                &reader.inspection().app_doc.controller.to_string(),
                                signer_directory(&principal.owner_user_id).await,
                            )
                            .await
                        }
                        None => (PikgSecurityLevel::Unsigned, None),
                    };
                    (level, trusted_by, metadata.source.clone())
                };
                let html = has_html_controls(&reader).await;
                let trust = assess(&reader.inspection().app_doc, html, level, signature, source.kind)
                    .with_trusted_by(trusted_by)
                    .for_actor(actor_kind(principal));
                let policy = if internal {
                    InstallPolicy::SystemInternal
                } else {
                    requested.unwrap_or_else(|| install_policy_for(level))
                };
                Ok(PackageFacts {
                    trust,
                    policy,
                    source,
                    size: Some(metadata.size),
                    reader: Some(reader),
                    dev_install: requested == Some(InstallPolicy::LocalDeveloper),
                })
            }
            InstallSource::Identifier { referrer, .. } => {
                let source = PikgSourceRecord {
                    kind: if internal {
                        PikgSourceKind::System
                    } else {
                        PikgSourceKind::Link
                    },
                    referrer,
                    ..Default::default()
                };
                let level = if internal {
                    PikgSecurityLevel::System
                } else {
                    PikgSecurityLevel::Unsigned
                };
                Ok(PackageFacts {
                    trust: PikgTrust {
                        security_level: level,
                        signer: None,
                        content_class: buckyos_api::pikg_trust::PikgContentClass::NodeCode,
                        risk_level: buckyos_api::pikg_trust::PikgRiskLevel::High,
                        source: source.kind,
                        risk_items: Vec::new(),
                        trusted_by: None,
                        counted_as_outside: false,
                    },
                    policy: if internal {
                        InstallPolicy::SystemInternal
                    } else {
                        requested.unwrap_or(InstallPolicy::Normal)
                    },
                    source,
                    size: None,
                    reader: None,
                    dev_install: requested == Some(InstallPolicy::LocalDeveloper),
                })
            }
        }
    }

    /// What this Zone holds for the package's AppId where the front door can see it (App installs, agent
    /// templates): `(version, app_doc_object_id)`.
    pub(crate) async fn installed_version(
        kind: PikgLandingKind,
        inspection: &InstallInspection,
    ) -> Result<Option<PikgInstalledVersion>, RPCErrors> {
        match kind {
            PikgLandingKind::App => Ok(Self::find_spec_for_inspection(inspection)
                .await?
                .map(|spec| PikgInstalledVersion {
                    version: spec.app_doc.version.clone(),
                    app_doc_object_id: spec.deployment.app_doc_object_id.to_string(),
                })),
            PikgLandingKind::AgentTemplate => {
                let app_id: &AppId = inspection.plan.app_instance_id.app_id();
                let key = buckyos_api::agent_template_record_key(&inspection.plan.owner_user_id, app_id);
                let client = get_buckyos_api_runtime()?.get_system_config_client().await?;
                match client.get(&key).await {
                    Ok(value) => {
                        let record: buckyos_api::AgentTemplateRecord =
                            serde_json::from_str(&value.value).map_err(|error| {
                                RPCErrors::ReasonError(format!("invalid template record `{key}`: {error}"))
                            })?;
                        Ok(Some(PikgInstalledVersion {
                            version: record.version,
                            app_doc_object_id: record.app_doc_object_id.to_string(),
                        }))
                    }
                    Err(SystemConfigError::KeyNotFound(_)) => Ok(None),
                    Err(error) => Err(RPCErrors::ReasonError(error.to_string())),
                }
            }
            PikgLandingKind::Aiws => {
                Self::aiws_library_entry(
                    &inspection.plan.owner_user_id,
                    inspection.plan.app_instance_id.app_id().as_str(),
                )
                .await
            }
            PikgLandingKind::ExtTools | PikgLandingKind::AgentSkills => Ok(None),
        }
    }

    /// Rule 4 against what is installed.
    pub(crate) fn version_rule(
        installed: Option<&PikgInstalledVersion>,
        inspection: &InstallInspection,
        options: PikgVersionRuleOptions,
    ) -> Result<PikgVersionDecision, PikgVersionRejection> {
        decide_version(
            installed.map(|i| (i.version.as_str(), i.app_doc_object_id.as_str())),
            &inspection.plan.app.version,
            &inspection.plan.app.object_id.to_string(),
            options,
        )
    }

    /// What `apps.inspect` adds next to the inspection.
    pub(crate) async fn inspect_summary(
        &self,
        facts: &PackageFacts,
        inspection: &InstallInspection,
        principal: &RpcAuthPrincipal,
        origin: AppSubmitOrigin,
    ) -> Result<PikgInspectSummary, RPCErrors> {
        let app_doc = &inspection.plan.app_doc;
        let kind = PikgLandingKind::of(app_doc.get_app_type()).ok_or_else(|| {
            RPCErrors::ReasonError("a `service` AppDoc is not a package".to_string())
        })?;
        let installed = Self::installed_version(kind, inspection).await?;
        let (version_decision, version_rejection) = match kind {
            PikgLandingKind::App | PikgLandingKind::AgentTemplate | PikgLandingKind::Aiws => {
                let options = if kind == PikgLandingKind::Aiws {
                    PikgVersionRuleOptions::default()
                } else {
                    facts.version_options(origin)
                };
                match Self::version_rule(installed.as_ref(), inspection, options) {
                    Ok(decision) => (Some(decision), None),
                    Err(rejection) => (None, Some(rejection)),
                }
            }
            _ => (None, None),
        };
        let size = match inspection.status.model.as_ref() {
            // a model App: the weights against the free space where they land (§4.3), no staging quota
            Some(model) => {
                let blocked = inspection.status.target_issues.iter().any(|issue| issue.ends_with("(disk_full)"));
                PikgSizeCheck {
                    bytes: model.size_bytes,
                    limit_bytes: model.disk_free_bytes.unwrap_or(u64::MAX),
                    exceeded: blocked,
                }
            }
            None => {
                let quota = self.staging_store.quota().await?;
                let limit = buckyos_api::pikg_size_limit(kind, quota.principal_quota_bytes);
                let bytes = facts.size.unwrap_or(0);
                PikgSizeCheck {
                    bytes,
                    limit_bytes: limit,
                    exceeded: bytes > limit,
                }
            }
        };
        let caller_is_admin = principal.user_type.is_privileged();
        let actor = inspect_actor(principal, facts.trust.risk_level);
        let mut blockers: Vec<String> = actor_blocker(principal, &actor)
            .map(str::to_string)
            .into_iter()
            .collect();
        if size.exceeded {
            blockers.push(PIKG_BLOCKER_SIZE_EXCEEDED.to_string());
        }
        if version_rejection.is_some() {
            blockers.push(PIKG_BLOCKER_VERSION_REJECTED.to_string());
        }
        let package_check = match (kind, facts.reader.as_deref()) {
            (PikgLandingKind::AgentTemplate, Some(reader)) => Some(agent_package_check(reader).await),
            _ => None,
        };
        if package_check.as_ref().is_some_and(|check| !check.ok) {
            blockers.push(PIKG_BLOCKER_PACKAGE_CHECK_FAILED.to_string());
        }
        Ok(PikgInspectSummary {
            trust: facts.trust.clone(),
            landing: PikgLanding {
                kind,
                installed,
                version_decision,
                version_rejection,
            },
            high_risk_params: PikgHighRiskParams::of(app_doc),
            standards: detect_standards(facts.reader.as_deref(), app_doc).await,
            caller_is_admin,
            actor,
            size,
            blockers,
            package_check,
            contents: match facts.reader.as_deref() {
                Some(reader) => package_contents(reader, kind).await,
                None => None,
            },
        })
    }
}

/// L1/L3: the proofs a package carries as attached objects (`objects/`, outside every dir closure): inclusion
/// proofs of a curator and `shared` actions. Other attached objects stay in the package. Returns them with the id
/// of the share action the installation follows: the latest one whose target is this AppDoc, else the latest one.
pub(crate) async fn attached_proofs(
    reader: &PikgReader,
) -> (Vec<buckyos_api::RepoProof>, Option<ObjId>) {
    let app_doc_object_id = reader.inspection().app_doc_object_id.clone();
    let mut proofs = Vec::new();
    let mut shares: Vec<(bool, u64, ObjId)> = Vec::new();
    for id in reader.attached_object_ids() {
        let Ok(Some(body)) = reader.read_object(&id).await else {
            continue;
        };
        match id.obj_type.as_str() {
            ndn_lib::OBJ_TYPE_INCLUSION_PROOF => {
                if let Ok(proof) = serde_json::from_str::<ndn_lib::InclusionProof>(&body) {
                    proofs.push(buckyos_api::RepoProof::collection(proof));
                }
            }
            ndn_lib::OBJ_TYPE_ACTION => {
                if let Ok(action) = serde_json::from_str::<ndn_lib::ActionObject>(&body) {
                    if action.action == ndn_lib::ACTION_TYPE_SHARED {
                        shares.push((action.target == app_doc_object_id, action.iat, id.clone()));
                        proofs.push(buckyos_api::RepoProof::action(action));
                    }
                }
            }
            _ => {}
        }
    }
    shares.sort_by_key(|(own, iat, _)| (*own, *iat));
    (proofs, shares.pop().map(|(_, _, id)| id))
}

/// Stores the attached proofs of a package in the Repo; returns the share action to chain the installation to
/// (when the Repo kept it).
pub(crate) async fn store_attached_proofs(
    repo: &buckyos_api::RepoClient,
    reader: &PikgReader,
) -> Option<ObjId> {
    let (proofs, share) = attached_proofs(reader).await;
    let mut share_stored = false;
    for proof in proofs {
        match repo.add_proof(proof).await {
            Ok(id) => share_stored |= share.as_ref().is_some_and(|share| share.to_string() == id),
            Err(error) => log::warn!("store an attached proof of {}: {error}", reader.pikg_digest()),
        }
    }
    share.filter(|_| share_stored)
}

/// M8: the Loader's start-up checks of an Agent template's `agent` package. A check that could not run on the
/// package (it does not unpack) fails; one this node cannot run (`skipped`) does not.
pub(crate) async fn agent_package_check(reader: &PikgReader) -> PikgPackageCheck {
    match crate::agent_mgr::check_agent_template_package(reader).await {
        Ok(check) => PikgPackageCheck {
            ok: check.ok,
            skipped: check.skipped,
            problems: check.problems,
        },
        Err(error) => PikgPackageCheck {
            ok: false,
            skipped: None,
            problems: vec![serde_json::json!({ "file": "", "message": error.to_string() })],
        },
    }
}

/// What a confirmation page lists of an aiws or ext_tools package, read from its manifest.
async fn package_contents(reader: &PikgReader, kind: PikgLandingKind) -> Option<Value> {
    match kind {
        PikgLandingKind::Aiws => {
            let bytes = reader.read_payload_file(AIWS_SUB_PKG, AIWS_MANIFEST).await.ok()??;
            let manifest: Value = serde_json::from_slice(&bytes).ok()?;
            let pick = |list: Option<&Value>, keys: &[&str]| -> Value {
                Value::Array(
                    list.and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .map(|item| {
                            Value::Object(
                                keys.iter()
                                    .filter_map(|key| item.get(*key).map(|value| (key.to_string(), value.clone())))
                                    .collect(),
                            )
                        })
                        .collect(),
                )
            };
            Some(serde_json::json!({
                "controls": pick(manifest.get("controls"), &["ident", "name", "kind", "title", "version"]),
                "workspace_templates": pick(manifest.get("workspace_templates"), &["id", "title", "category"]),
            }))
        }
        PikgLandingKind::ExtTools => crate::ext_tools_mgr::ext_manifest_of_pikg(reader)
            .await
            .ok()
            .and_then(|manifest| serde_json::to_value(manifest).ok()),
        _ => None,
    }
}

pub(crate) fn version_rejection_error(rejection: &PikgVersionRejection) -> buckyos_api::InstallError {
    let code = match rejection {
        PikgVersionRejection::Downgrade { .. } => buckyos_api::InstallErrorCode::DowngradeNotAllowed,
        PikgVersionRejection::SameVersionDifferentContent { .. } => {
            buckyos_api::InstallErrorCode::Conflict
        }
        PikgVersionRejection::InvalidVersion { .. } => buckyos_api::InstallErrorCode::InvalidPackage,
    };
    buckyos_api::InstallError::new(
        buckyos_api::InstallStage::Inspect,
        code,
        false,
        rejection.to_string(),
    )
    .with_details(serde_json::to_value(rejection).unwrap_or(Value::Null))
}

impl ControlPanelServer {
    /// The installation an `apps.rollback` / `apps.reconfigure` request names, and its install record.
    async fn installation_and_record(
        &self,
        req: &RPCRequest,
        principal: &RpcAuthPrincipal,
    ) -> Result<(buckyos_api::AppServiceSpec, buckyos_api::InstallRecord), RPCErrors> {
        let spec = self.resolve_app_selector(req, principal).await?.spec;
        let key = buckyos_api::install_record_key(spec.owner_user_id.as_str(), spec.app_id());
        let client = get_buckyos_api_runtime()?.get_system_config_client().await?;
        let value = client.get(&key).await.map_err(|error| match error {
            SystemConfigError::KeyNotFound(_) => RPCErrors::ReasonError(format!(
                "{} was not installed by the App Installer",
                spec.app_instance_id
            )),
            other => RPCErrors::ReasonError(other.to_string()),
        })?;
        let record: buckyos_api::InstallRecord = serde_json::from_str(&value.value)
            .map_err(|error| RPCErrors::ReasonError(format!("invalid install record: {error}")))?;
        Ok((spec, record))
    }

    /// Rule A for `apps.rollback` / `apps.reconfigure`: planning is open to every actor, submitting is a change.
    fn change_of_plan_or_submit(req: &RPCRequest) -> PackageChange {
        if Self::param_str(req, "approved_plan_fingerprint").is_some() {
            PackageChange::COMMIT
        } else {
            PackageChange::PLAN
        }
    }

    /// The installation a rollback or reconfiguration changes, after rule A: an Agent submitting it is measured by
    /// the risk level recorded at install (the package it goes to is measured again when it is submitted).
    async fn installation_and_record_for_change(
        &self,
        req: &RPCRequest,
        principal: &RpcAuthPrincipal,
    ) -> Result<(buckyos_api::AppServiceSpec, buckyos_api::InstallRecord), RPCErrors> {
        let change = Self::change_of_plan_or_submit(req);
        require_package_actor(principal, change)?;
        let (spec, record) = self.installation_and_record(req, principal).await?;
        if change.sudo {
            require_package_actor(principal, PackageChange::recorded(record.pikg.as_ref()))?;
        }
        Ok((spec, record))
    }

    /// Stages a PIKG this Zone kept for an installation, owned by the caller.
    async fn stage_kept_pikg(
        &self,
        principal: &RpcAuthPrincipal,
        obj_id: &ObjId,
    ) -> Result<String, RPCErrors> {
        let runtime = get_buckyos_api_runtime()?;
        let metadata = self
            .staging_store
            .stage_held_object(
                obj_id,
                &principal.username,
                &principal.authenticated_app_id,
                &runtime.zone_id,
                PikgSourceRecord {
                    kind: PikgSourceKind::ZoneFile,
                    note: Some("kept by this Zone for the installation".to_string()),
                    ..Default::default()
                },
            )
            .await?;
        Ok(metadata.handle.to_string())
    }

    /// Either the plan to approve (no `approved_plan_fingerprint`: the inspection of the change, with the front
    /// door's additions and the `staging_handle` it uses) or the submitted change (`plan` from that first answer,
    /// `approved_plan_fingerprint`, `idempotency_key`).
    async fn plan_or_submit(
        &self,
        req: &RPCRequest,
        principal: &RpcAuthPrincipal,
        source: InstallSource,
        owner_user_id: &str,
        install_params: Value,
        origin: AppSubmitOrigin,
    ) -> Result<Value, RPCErrors> {
        let mut params = serde_json::json!({
            "source": source,
            "owner_user_id": owner_user_id,
            "options": { "install_params": install_params },
        });
        for key in ["plan", "approved_plan_fingerprint", "idempotency_key"] {
            if let Some(value) = req.params.get(key).filter(|value| !value.is_null()) {
                params[key] = value.clone();
            }
        }
        let inner = RPCRequest {
            method: req.method.clone(),
            params,
            seq: req.seq,
            token: req.token.clone(),
            trace_id: req.trace_id.clone(),
        };
        let handle = match &source {
            InstallSource::LocalPikg { staging_handle } => Some(staging_handle.clone()),
            InstallSource::Identifier { .. } => None,
        };
        if Self::param_str(req, "approved_plan_fingerprint").is_none() {
            let mut value = self
                .inspect_response(
                    &inner,
                    principal,
                    buckyos_api::TASK_DATA_TYPE_APP_UPDATE,
                    None,
                    origin,
                )
                .await?;
            value["staging_handle"] = serde_json::json!(handle);
            return Ok(value);
        }
        let response = self.submit_app(inner, Some(principal), origin).await?;
        match response.result {
            ::kRPC::RPCResult::Success(value) => Ok(value),
            ::kRPC::RPCResult::Failed(error) => Err(RPCErrors::ReasonError(error)),
        }
    }

    /// `apps.rollback { app_instance_id, plan?, approved_plan_fingerprint?, idempotency_key? }` (I9): back to the
    /// version the last upgrade replaced, the only downgrade rule 4 allows. The data is not rolled back. The kept
    /// PIKG is staged again and runs through the same inspection and confirmation as an upgrade.
    pub(crate) async fn handle_apps_rollback(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<::kRPC::RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let (spec, record) = self.installation_and_record_for_change(&req, principal).await?;
        if spec.app_doc.get_app_type() == buckyos_api::AppType::Model {
            return Err(RPCErrors::ReasonError(format!(
                "{} is a model App: it keeps no previous version to go back to",
                spec.app_instance_id
            )));
        }
        if spec.spec_config.rdb_upgrade.is_some() {
            let client = get_buckyos_api_runtime()?.get_system_config_client().await?;
            crate::app_servcie_mgr::check_rdb_rollback(&client, &spec, &record).await?;
        }
        let previous = record.previous.ok_or_else(|| {
            RPCErrors::ReasonError(format!(
                "{} has no previous version to go back to",
                spec.app_instance_id
            ))
        })?;
        let kept = previous.pikg_obj_id.ok_or_else(|| {
            RPCErrors::ReasonError(format!(
                "the package of {} {} was not kept",
                spec.app_instance_id, previous.app.version
            ))
        })?;
        let handle = self.stage_kept_pikg(principal, &kept).await?;
        let mut value = self
            .plan_or_submit(
                &req,
                principal,
                InstallSource::local_pikg(handle),
                &spec.owner_user_id,
                serde_json::to_value(&previous.install_params).unwrap_or(Value::Null),
                AppSubmitOrigin::Rollback,
            )
            .await?;
        value["rollback"] = serde_json::json!({
            "from_version": record.app.version,
            "to_version": previous.app.version,
            "to_app_doc_object_id": previous.app.object_id,
            "data_rolled_back": false,
        });
        Ok(::kRPC::RPCResponse::new(::kRPC::RPCResult::Success(value), req.seq))
    }

    /// `apps.reconfigure { app_instance_id, install_params, plan?, approved_plan_fingerprint?, idempotency_key? }`
    /// (M3): the installed AppDoc with new parameters becomes a new generation of the spec, through the same
    /// inspection and confirmation as an upgrade.
    pub(crate) async fn handle_apps_reconfigure(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<::kRPC::RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        require_package_actor(principal, Self::change_of_plan_or_submit(&req))?;
        let install_params = req
            .params
            .get("install_params")
            .filter(|value| value.is_object())
            .cloned()
            .ok_or_else(|| RPCErrors::ParseRequestError("install_params is required".to_string()))?;
        serde_json::from_value::<buckyos_api::InstallParams>(install_params.clone())
            .map_err(|error| RPCErrors::ParseRequestError(format!("invalid install_params: {error}")))?;
        let (spec, record) = self.installation_and_record_for_change(&req, principal).await?;
        let source = match record.pikg_obj_id.as_ref() {
            Some(kept) => InstallSource::local_pikg(self.stage_kept_pikg(principal, kept).await?),
            None => InstallSource::identifier(spec.app_did.to_string(), None),
        };
        let value = self
            .plan_or_submit(
                &req,
                principal,
                source,
                &spec.owner_user_id,
                install_params,
                AppSubmitOrigin::Reconfigure,
            )
            .await?;
        Ok(::kRPC::RPCResponse::new(::kRPC::RPCResult::Success(value), req.seq))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use buckyos_api::{AppDoc, AppType, UserType};
    use name_lib::DID;

    fn principal(user_type: UserType, app: &str, control_panel: bool, sudo: bool) -> RpcAuthPrincipal {
        RpcAuthPrincipal {
            username: "alice".to_string(),
            owner_user_id: "alice".to_string(),
            authenticated_app_id: app.to_string(),
            user_type,
            owner_did: "did:bns:alice".to_string(),
            is_user_session: true,
            is_control_panel_session: control_panel,
            principal_kind: buckyos_api::TokenPrincipalKind::User,
            agent_permission_mode: None,
            session: crate::PrincipalSession {
                is_sudo: sudo,
                ..Default::default()
            },
        }
    }

    /// alice's command line, signed in with her private key.
    fn cli(user_type: UserType) -> RpcAuthPrincipal {
        let mut cli = principal(user_type, "system:buckycli", false, false);
        cli.session.auth_method = Some(buckyos_api::AuthMethod::Assertion);
        cli
    }

    /// A device's session on the same target (`TokenPrincipalKind::Device` reads as Root).
    fn device() -> RpcAuthPrincipal {
        let mut device = cli(UserType::Root);
        device.username = "ood1".to_string();
        device.is_user_session = false;
        device.principal_kind = TokenPrincipalKind::Device;
        device
    }

    fn code(result: Result<(), RPCErrors>) -> Option<String> {
        result.err().map(|error| {
            let text = error.to_string();
            text[text.find("[install:").unwrap() + 9..]
                .split(']')
                .next()
                .unwrap()
                .to_string()
        })
    }

    const JARVIS: &str = "jarvis.test.buckyos.io";

    fn jarvis_did() -> String {
        AgentId::parse(JARVIS).unwrap().agent_did().to_string()
    }

    fn agent(kind: TokenPrincipalKind, user_type: UserType, mode: AgentPermissionMode) -> RpcAuthPrincipal {
        let mut agent = principal(user_type, "app:jarvis.test.buckyos.io@alice", false, false);
        agent.is_user_session = false;
        agent.principal_kind = kind;
        agent.agent_permission_mode = Some(mode);
        if kind == TokenPrincipalKind::Agent {
            agent.username = jarvis_did();
        }
        agent
    }

    fn check(principal: &RpcAuthPrincipal, change: PackageChange) -> Option<String> {
        code(require_package_actor(principal, change).map(|_| ()))
    }

    #[test]
    fn administrators_change_packages_from_the_control_panel_with_sudo_or_the_command_line() {
        let desktop = |user_type, sudo| principal(user_type, "system:control-panel", true, sudo);
        let high = PackageChange::commit(PikgRiskLevel::High);
        assert_eq!(check(&desktop(UserType::User, true), high).as_deref(), Some("admin_required"));
        assert_eq!(check(&desktop(UserType::Admin, false), PackageChange::PLAN), None);
        assert_eq!(check(&desktop(UserType::Admin, false), high).as_deref(), Some("sudo_required"));
        assert_eq!(check(&desktop(UserType::Admin, false), high.without_sudo()), None);
        let admin = require_package_actor(&desktop(UserType::Admin, true), high).unwrap();
        assert_eq!(
            admin,
            PackageActor { kind: PikgActorKind::Admin, owner_user_id: "alice".to_string(), acting_agent: None }
        );
        let delete = PackageChange { sudo: true, agent: AgentGate::Password("deleting an App's data") };
        assert_eq!(check(&desktop(UserType::Admin, true), delete), None);
        let admin_cli = cli(UserType::Admin);
        assert!(is_cli_user_session(&admin_cli));
        assert_eq!(require_package_actor(&admin_cli, high).unwrap().kind, PikgActorKind::Cli);
        assert_eq!(check(&admin_cli, delete), None);
        assert!(is_cli_user_session(&cli(UserType::User)));
        assert_eq!(check(&cli(UserType::User), high).as_deref(), Some("admin_required"));
        let app = principal(UserType::Admin, "app:notes@alice", false, true);
        assert_eq!(check(&app, high).as_deref(), Some("session_not_allowed"));
        assert_eq!(check(&device(), high).as_deref(), Some("session_not_allowed"));
        let mut old_target = cli(UserType::Admin);
        old_target.authenticated_app_id = "app:buckycli@alice".to_string();
        let mut password = cli(UserType::Admin);
        password.session.auth_method = Some(buckyos_api::AuthMethod::Password);
        let mut unknown_method = cli(UserType::Admin);
        unknown_method.session.auth_method = None;
        let mut external = cli(UserType::Admin);
        external.session.is_external = true;
        for (case, other) in [
            ("old App target", old_target),
            ("password", password),
            ("no auth method", unknown_method),
            ("external", external),
            ("device", device()),
        ] {
            assert!(!is_cli_user_session(&other), "{case}");
            assert_eq!(check(&other, high).as_deref(), Some("session_not_allowed"), "{case}");
        }
    }

    #[test]
    fn only_an_administrators_command_line_names_the_install_policy() {
        let ask = |principal: &RpcAuthPrincipal, options: Value| {
            let request = RPCRequest::new("apps.submit", serde_json::json!({ "options": options }));
            ControlPanelServer::requested_policy(&request, principal)
        };
        let policy = |name: &str| serde_json::json!({ "policy": name });
        let admin_cli = cli(UserType::Admin);
        for (name, expected) in [
            ("LOCAL_DEVELOPER", InstallPolicy::LocalDeveloper),
            ("NORMAL", InstallPolicy::Normal),
        ] {
            assert_eq!(ask(&admin_cli, policy(name)).unwrap(), Some(expected));
        }
        let desktop = |sudo| principal(UserType::Admin, "system:control-panel", true, sudo);
        for caller in [
            desktop(false),
            desktop(true),
            cli(UserType::User),
            device(),
            agent(TokenPrincipalKind::App, UserType::Admin, AgentPermissionMode::ReadWrite),
        ] {
            for name in ["LOCAL_DEVELOPER", "NORMAL"] {
                assert_eq!(
                    code(ask(&caller, policy(name)).map(|_| ())).as_deref(),
                    Some("policy_not_allowed"),
                    "{caller:?}"
                );
            }
            assert_eq!(ask(&caller, serde_json::json!({})).unwrap(), None);
            assert_eq!(ask(&caller, serde_json::json!({ "offline": true, "policy": null })).unwrap(), None);
        }
        for caller in [&admin_cli, &desktop(true)] {
            for bad in [policy("WHATEVER"), serde_json::json!({ "policy": 1 })] {
                assert!(matches!(ask(caller, bad), Err(RPCErrors::ParseRequestError(_))));
            }
            assert!(matches!(ask(caller, policy("SYSTEM_INTERNAL")), Err(RPCErrors::ReasonError(_))));
        }
    }

    #[tokio::test]
    async fn submit_refuses_the_policy_before_it_asks_for_a_password() {
        let server = ControlPanelServer::new();
        for sudo in [false, true] {
            let desktop = principal(UserType::Admin, "system:control-panel", true, sudo);
            let submit = |params: Value| {
                server.submit_app(RPCRequest::new("apps.submit", params), Some(&desktop), AppSubmitOrigin::Rpc)
            };
            let refused = submit(serde_json::json!({ "options": { "policy": "LOCAL_DEVELOPER" } })).await;
            assert_eq!(code(refused.map(|_| ())).as_deref(), Some("policy_not_allowed"), "sudo: {sudo}");
            if !sudo {
                let refused = submit(serde_json::json!({})).await;
                assert_eq!(code(refused.map(|_| ())).as_deref(), Some("sudo_required"));
            }
        }
    }

    #[test]
    fn inspect_says_why_the_caller_cannot_install() {
        let blocker = |principal: &RpcAuthPrincipal, risk| actor_blocker(principal, &inspect_actor(principal, risk));
        let low = PikgRiskLevel::Low;
        let desktop = |user_type, sudo| principal(user_type, "system:control-panel", true, sudo);
        assert_eq!(blocker(&desktop(UserType::Admin, false), low), None, "a password away");
        assert_eq!(blocker(&desktop(UserType::Admin, true), low), None);
        assert_eq!(blocker(&cli(UserType::Admin), PikgRiskLevel::High), None);
        assert_eq!(blocker(&desktop(UserType::User, true), low), Some("admin_required"));
        assert_eq!(blocker(&cli(UserType::User), low), Some("admin_required"));
        assert_eq!(blocker(&device(), low), Some("session_not_allowed"));
        assert!(!inspect_actor(&device(), low).needs_password);
        assert_eq!(blocker(&principal(UserType::Admin, "app:notes@alice", false, true), low), Some("session_not_allowed"));
        let mut external = desktop(UserType::Admin, false);
        external.session.is_external = true;
        assert_eq!(blocker(&external, low), Some("session_not_allowed"));
        let rw = agent(TokenPrincipalKind::App, UserType::Admin, AgentPermissionMode::ReadWrite);
        assert_eq!(blocker(&rw, PikgRiskLevel::Medium), None);
        assert_eq!(blocker(&rw, PikgRiskLevel::High), Some("password_required"));
        let ro = agent(TokenPrincipalKind::App, UserType::Admin, AgentPermissionMode::ReadOnly);
        assert_eq!(blocker(&ro, low), Some("session_not_allowed"));
    }

    #[test]
    fn an_administrators_agent_changes_packages_unless_they_are_high_risk() {
        for kind in [TokenPrincipalKind::App, TokenPrincipalKind::Agent] {
            let rw = agent(kind, UserType::Admin, AgentPermissionMode::ReadWrite);
            for risk in [PikgRiskLevel::Low, PikgRiskLevel::Medium] {
                let actor = require_package_actor(&rw, PackageChange::commit(risk)).unwrap();
                assert_eq!(
                    actor,
                    PackageActor {
                        kind: PikgActorKind::Agent,
                        owner_user_id: "alice".to_string(),
                        acting_agent: Some(jarvis_did()),
                    },
                    "{kind:?} {risk:?}"
                );
            }
            assert_eq!(check(&rw, PackageChange::PLAN), None, "it inspects and plans anything");
            assert_eq!(check(&rw, PackageChange::COMMIT), None, "the level is checked once known");
            let high = check(&rw, PackageChange::commit(PikgRiskLevel::High));
            assert_eq!(high.as_deref(), Some("password_required"));
            assert_eq!(check(&rw, PackageChange::recorded(None)).as_deref(), Some("password_required"), "no record: high");
            let delete = PackageChange { sudo: true, agent: AgentGate::Password("deleting an App's data") };
            assert_eq!(check(&rw, delete).as_deref(), Some("password_required"));
            let error = require_package_actor(&rw, PackageChange::commit(PikgRiskLevel::High)).unwrap_err().to_string();
            assert!(error.contains("ask alice to confirm it"), "{error}");

            let ro = agent(kind, UserType::Admin, AgentPermissionMode::ReadOnly);
            assert_eq!(check(&ro, PackageChange::PLAN).as_deref(), Some("session_not_allowed"));
            assert_eq!(check(&ro, PackageChange::commit(PikgRiskLevel::Low)).as_deref(), Some("session_not_allowed"));

            let of_user = agent(kind, UserType::User, AgentPermissionMode::ReadWrite);
            assert_eq!(check(&of_user, PackageChange::commit(PikgRiskLevel::Low)).as_deref(), Some("admin_required"));
        }
        let mut restricted = agent(TokenPrincipalKind::App, UserType::Admin, AgentPermissionMode::ReadWrite);
        restricted.session.is_external = true;
        assert_eq!(check(&restricted, PackageChange::PLAN).as_deref(), Some("session_not_allowed"));
    }

    #[test]
    fn inspect_tells_the_caller_whether_it_needs_a_password() {
        let rw = agent(TokenPrincipalKind::App, UserType::Admin, AgentPermissionMode::ReadWrite);
        let high = inspect_actor(&rw, PikgRiskLevel::High);
        assert_eq!((high.kind, high.needs_password), (PikgActorKind::Agent, true));
        assert_eq!(high.acting_agent, Some(jarvis_did()));
        assert!(!inspect_actor(&rw, PikgRiskLevel::Medium).needs_password);
        let desktop = inspect_actor(&principal(UserType::Admin, "system:control-panel", true, false), PikgRiskLevel::Low);
        assert_eq!((desktop.kind, desktop.needs_password), (PikgActorKind::Admin, true));
        let sudo = inspect_actor(&principal(UserType::Admin, "system:control-panel", true, true), PikgRiskLevel::High);
        assert!(!sudo.needs_password);
        let cli = inspect_actor(&cli(UserType::Admin), PikgRiskLevel::High);
        assert_eq!((cli.kind, cli.needs_password), (PikgActorKind::Cli, false));
        let user = inspect_actor(&principal(UserType::User, "system:control-panel", true, true), PikgRiskLevel::Low);
        assert_eq!(user.kind, PikgActorKind::None);
        assert_eq!(
            serde_json::to_value(&high).unwrap(),
            serde_json::json!({"kind": "agent", "needs_password": true, "owner_user_id": "alice", "acting_agent": jarvis_did()})
        );
    }

    /// The owner's answer on declared sources (2026-12-02): an Agent's install of a package nobody here signed counts as
    /// from outside; signed by one of the Zone's Agents, it is self-signed; a person's session is rated as before.
    #[test]
    fn an_agent_installs_what_nobody_signed_as_if_it_came_from_outside() {
        use buckyos_api::pikg_trust::{risk_level_of, PikgContentClass};
        let trust = |level: PikgSecurityLevel, class: PikgContentClass| PikgTrust {
            security_level: level,
            signer: None,
            content_class: class,
            risk_level: risk_level_of(class, level, PikgSourceKind::ZoneFile),
            source: PikgSourceKind::ZoneFile,
            risk_items: Vec::new(),
            trusted_by: None,
            counted_as_outside: false,
        };
        let commit = |principal: &RpcAuthPrincipal, trust: &PikgTrust| {
            let trust = trust.clone().for_actor(actor_kind(principal));
            require_package_actor(principal, PackageChange::commit(trust.risk_level))
                .map_err(|error| with_signing_hint(error, &trust))
                .map(|_| ())
        };
        let web = trust(PikgSecurityLevel::Unsigned, PikgContentClass::SandboxedCode);
        let signed_web = trust(PikgSecurityLevel::SelfSigned, PikgContentClass::SandboxedCode);
        let plain_aiws = trust(PikgSecurityLevel::Unsigned, PikgContentClass::NoCode);
        for kind in [TokenPrincipalKind::App, TokenPrincipalKind::Agent] {
            let rw = agent(kind, UserType::Admin, AgentPermissionMode::ReadWrite);
            assert_eq!(actor_kind(&rw), PikgActorKind::Agent);
            let refused = commit(&rw, &web).unwrap_err().to_string();
            assert!(refused.contains("[install:password_required]") && refused.contains("buckyos pikg sign"), "{refused}");
            assert!(commit(&rw, &signed_web).is_ok(), "an Agent of the Zone signed it");
            assert!(commit(&rw, &plain_aiws).is_ok(), "no code stays low");
            let high_anyway = trust(PikgSecurityLevel::Friend, PikgContentClass::NodeCode);
            let refused = commit(&rw, &high_anyway).unwrap_err().to_string();
            assert!(!refused.contains("buckyos pikg sign"), "a friend signed it: signing again is no way out: {refused}");
        }
        let desktop = principal(UserType::Admin, "system:control-panel", true, true);
        assert_eq!(actor_kind(&desktop), PikgActorKind::Admin);
        assert_eq!(web.clone().for_actor(actor_kind(&desktop)).risk_level, PikgRiskLevel::Medium);
        assert!(commit(&desktop, &web).is_ok());
        let cli = cli(UserType::Admin);
        assert_eq!(actor_kind(&cli), PikgActorKind::Cli);
        assert!(!web.clone().for_actor(actor_kind(&cli)).counted_as_outside);
        assert_eq!(actor_kind(&principal(UserType::User, "system:control-panel", true, true)), PikgActorKind::None);
    }

    #[test]
    fn an_agents_own_session_reaches_the_package_methods() {
        for method in [
            "apps.staging.finalize",
            "apps.inspect",
            "apps.plan.recompute",
            "apps.submit",
            "apps.install.confirm",
            "apps.install.status",
            "apps.upgrade",
            "apps.rollback",
            "apps.reconfigure",
            "apps.uninstall",
            "apps.shelf.publish",
            "ext_tools.import",
            "ext_tools.set_desired",
            "agent.template.delete",
            "agent.sign_app_doc",
        ] {
            assert!(is_package_method(method), "{method}");
        }
        for method in ["apps.start", "agent.update", "user.create", "apps.share.set"] {
            assert!(!is_package_method(method), "{method}");
        }
    }

    #[test]
    fn risk_levels_order() {
        assert_eq!(higher_risk(PikgRiskLevel::Low, PikgRiskLevel::Medium), PikgRiskLevel::Medium);
        assert_eq!(higher_risk(PikgRiskLevel::High, PikgRiskLevel::Low), PikgRiskLevel::High);
        assert_eq!(recorded_risk(None), PikgRiskLevel::High);
    }

    #[tokio::test]
    async fn a_declared_garden_without_its_file_is_reported_not_blocked() {
        let owner = DID::from_str("did:bns:alice").unwrap();
        let mut doc: AppDoc = AppDoc::builder(AppType::Web, "garden-notes", "1.0.0", "alice", &owner)
            .web_pkg(
                buckyos_api::SubPkgDesc::new("all.web.garden-notes.alice.bns.did#1.0.0")
                    .package_meta_object_id(ObjId::new_by_raw("pkg".to_string(), vec![1; 32])),
            )
            .build()
            .unwrap();
        doc._base.categories = vec!["web".to_string(), "garden".to_string()];
        let standards = detect_standards(None, &doc).await;
        assert_eq!(standards.len(), 1);
        assert_eq!(standards[0].standard, "garden");
        assert!(standards[0].declared);
        assert_eq!(standards[0].missing, vec!["web/garden.json".to_string()]);
        doc._base.categories = vec!["web".to_string()];
        assert!(detect_standards(None, &doc).await.is_empty());
    }

    async fn pikg_with_attached_objects(root: &std::path::Path) -> PikgReader {
        use crate::pikg::PikgBuilder;
        use flate2::{write::GzEncoder, Compression};
        use ndn_lib::{build_named_object_by_json, ChunkId, ChunkType, OBJ_TYPE_PKG};
        use package_lib::PackageMeta;
        use sha2::{Digest, Sha256};

        tokio::fs::create_dir_all(root).await.unwrap();
        let payload = root.join("web.tar.gz");
        let mut archive = tar::Builder::new(GzEncoder::new(
            std::fs::File::create(&payload).unwrap(),
            Compression::default(),
        ));
        let mut header = tar::Header::new_gnu();
        header.set_size(5);
        header.set_mode(0o644);
        header.set_cksum();
        archive.append_data(&mut header, "index.html", &b"hello"[..]).unwrap();
        archive.into_inner().unwrap().finish().unwrap();
        let bytes = tokio::fs::read(&payload).await.unwrap();
        let owner = DID::new("bns", "tester");
        let mut meta = PackageMeta::new("all.web.demo.tester.bns.did", "0.1.0", "tester", &owner, None);
        meta.size = bytes.len() as u64;
        meta.content = ChunkId::from_mix_hash_result(bytes.len() as u64, &Sha256::digest(&bytes), ChunkType::Mix256)
            .to_string();
        let meta_value = serde_json::to_value(meta).unwrap();
        let (meta_id, _) = build_named_object_by_json(OBJ_TYPE_PKG, &meta_value);
        let mut desc = buckyos_api::SubPkgDesc::new("all.web.demo.tester.bns.did#0.1.0");
        desc.pkg_objid = Some(meta_id);
        let app = AppDoc::builder(AppType::Web, "demo", "0.1.0", "tester", &owner)
            .web_pkg(desc)
            .build()
            .unwrap();
        let app_value = serde_json::to_value(&app).unwrap();
        let (app_doc_id, _) = build_named_object_by_json(buckyos_api::OBJ_TYPE_APP_DOC, &app_value);
        let other = ObjId::new_by_raw("cyfile".to_string(), vec![9; 32]);
        let share = |target: &ObjId, iat: u64| {
            serde_json::to_value(ndn_lib::ActionObject {
                subject: buckyos_api::repo_actor_obj_id("did:bns:carol"),
                action: ndn_lib::ACTION_TYPE_SHARED.to_string(),
                target: target.clone(),
                base_on: None,
                details: None,
                iat,
                exp: iat + 1000,
            })
            .unwrap()
        };
        let inclusion = serde_json::json!({
            "content_id": app_doc_id.to_string(),
            "content_obj": app_value,
            "curator": "did:bns:curator",
            "editor": [],
            "meta": null,
            "rank": 80,
            "iat": 1,
            "exp": 2,
        });
        let (builder, _) = PikgBuilder::new()
            .app_doc(&app)
            .unwrap()
            .add_package_meta_value(meta_value)
            .unwrap();
        let (builder, _) = builder.add_attached_object(ndn_lib::OBJ_TYPE_INCLUSION_PROOF, &inclusion).unwrap();
        let (builder, own_share) = builder.add_attached_object(ndn_lib::OBJ_TYPE_ACTION, &share(&app_doc_id, 10)).unwrap();
        let (builder, _) = builder.add_attached_object(ndn_lib::OBJ_TYPE_ACTION, &share(&other, 20)).unwrap();
        let (builder, _) = builder
            .add_attached_object("receipt", &serde_json::json!({ "content_name": "demo", "buyer": "alice" }))
            .unwrap();
        let path = root.join("demo.pikg");
        builder.add_payload_file("web", &payload).unwrap().write_to(&path).await.unwrap();
        let reader = PikgReader::open(&path, None).await.unwrap();
        assert_eq!(reader.inspection().app_doc_object_id, app_doc_id);
        assert_eq!(reader.attached_object_ids().len(), 4);
        let _ = own_share;
        reader
    }

    #[tokio::test]
    async fn attached_proofs_go_to_the_repo_and_the_own_share_heads_the_chain() {
        let root = std::env::temp_dir().join(format!("a1-attached-{}", uuid::Uuid::new_v4().simple()));
        let reader = pikg_with_attached_objects(&root).await;
        let (proofs, share) = attached_proofs(&reader).await;
        let kinds: Vec<&str> = proofs
            .iter()
            .map(|proof| match proof {
                buckyos_api::RepoProof::Collection(_) => "collection",
                buckyos_api::RepoProof::Action(_) => "action",
            })
            .collect();
        assert_eq!(kinds.iter().filter(|kind| **kind == "collection").count(), 1);
        assert_eq!(kinds.iter().filter(|kind| **kind == "action").count(), 2, "the receipt stays in the package");
        let share = share.expect("a share action to chain to");
        let body = reader.read_object(&share).await.unwrap().unwrap();
        let action: ndn_lib::ActionObject = serde_json::from_str(&body).unwrap();
        assert_eq!(action.target, reader.inspection().app_doc_object_id, "the share of this AppDoc, not the later one");
        tokio::fs::remove_dir_all(root).await.unwrap();
    }

    #[test]
    fn version_rejections_keep_their_rule_4_code() {
        let error = version_rejection_error(&PikgVersionRejection::Downgrade {
            installed: "1.2.0".to_string(),
            offered: "1.1.0".to_string(),
        });
        assert_eq!(error.code, buckyos_api::InstallErrorCode::DowngradeNotAllowed);
        assert_eq!(error.details.unwrap()["code"], "downgrade");
        let error = version_rejection_error(&PikgVersionRejection::SameVersionDifferentContent {
            version: "1.0.0".to_string(),
        });
        assert_eq!(error.code, buckyos_api::InstallErrorCode::Conflict);
    }
}
