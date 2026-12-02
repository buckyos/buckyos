//! The front door of every package (doc/pikg/types.md): who may install (§3.7, I4), the security and risk levels
//! (rule 6, §3.13), the version rule (rule 4), the record (rule 3), and what `apps.inspect` adds so the installer
//! dialog can show any type of package before it is routed to its landing side.

use crate::app_installer::AppSubmitOrigin;
use crate::pikg::PikgReader;
use crate::{ControlPanelServer, RpcAuthPrincipal};
use ::kRPC::{RPCErrors, RPCRequest};
use buckyos_api::pikg_trust::{
    assess, classify_signer, decide_version, install_policy_for, PikgInstallRecord,
    PikgSecurityLevel, PikgSourceKind, PikgSourceRecord, PikgTrust, PikgVersionDecision,
    PikgVersionRejection, PikgVersionRuleOptions, SignerDirectory,
};
use buckyos_api::{
    get_buckyos_api_runtime, AppDoc, AppId, AppType, InstallInspection, InstallPolicy,
    InstallSource, PikgHighRiskParams, PikgInspectSummary, PikgInstalledVersion, PikgLanding,
    PikgLandingKind, PikgPackageCheck, PikgSizeCheck, PikgStagingPurpose, PikgStandardCheck,
    SystemConfigError, AIWS_SUB_PKG, PIKG_BLOCKER_ADMIN_REQUIRED, PIKG_BLOCKER_PACKAGE_CHECK_FAILED,
    PIKG_BLOCKER_SIZE_EXCEEDED, PIKG_BLOCKER_VERSION_REJECTED,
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

/// The command line's session: a user session of `app:buckycli@<user>`. It is opened with the user's password or
/// private key on every run and is not refreshed, so it stands where the Desktop asks for a sudo password.
pub(crate) fn is_cli_user_session(principal: &RpcAuthPrincipal) -> bool {
    principal.is_user_session
        && principal.authenticated_app_id == format!("app:buckycli@{}", principal.owner_user_id)
}

/// Installing from a package file is a Zone administrator's act (§3.7, I4): from the administrator's Control
/// Panel session, confirmed with a sudo session when it changes the Zone (`sudo`), or from the command line.
/// Errors carry `[install:admin_required]`, `[install:session_not_allowed]` or `[install:sudo_required]`.
pub(crate) fn require_install_admin(principal: &RpcAuthPrincipal, sudo: bool) -> Result<(), RPCErrors> {
    if !principal.user_type.is_privileged() {
        return Err(denied(
            "admin_required",
            "only a Zone administrator installs, upgrades, removes or publishes packages",
        ));
    }
    let cli = is_cli_user_session(principal);
    if principal.is_restricted() || !(principal.is_control_panel_session || cli) {
        return Err(denied(
            "session_not_allowed",
            "installing needs the administrator's Control Panel session or the command line",
        ));
    }
    if sudo && !cli && !principal.session.is_sudo {
        return Err(denied(
            "sudo_required",
            "confirm with your password (sudo) to change what is installed",
        ));
    }
    Ok(())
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
        let anchored = matches!(
            inspection.plan.resolution.evidence,
            Some(buckyos_api::DidEvidenceLevel::Anchored)
        );
        let level = if anchored {
            PikgSecurityLevel::Trusted
        } else {
            PikgSecurityLevel::Unsigned
        };
        self.trust = assess(&inspection.plan.app_doc, false, level, None, self.source.kind);
    }

    /// The record of rule 3 for an approved installation.
    pub(crate) fn record(
        &self,
        inspection: &InstallInspection,
        approved_by: &str,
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
            approved_by: approved_by.to_string(),
            approved_at: buckyos_get_unix_timestamp(),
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

/// Who the signer is, as the installer knows them (G3).
async fn signer_directory(installer_user_id: &str) -> SignerDirectory {
    buckyos_api::pikg_trust::load_signer_directory(installer_user_id).await
}

const GARDEN_SCHEMA: &str = "buckyos.garden/1";
const PAPER_ISSUE_ROLES: &[&str] = &["hd", "lead", "s1-title", "s1-i1", "analysis"];
const PAPER_LIVING_ROLES: &[&str] = &["hd", "latest", "u1-title", "u1-i1"];

/// N7 (doc/pikg/types.md §9): the minimal detector of each standard a package declares, and of each standard whose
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
    /// `options.policy` the caller asked for: kept for debugging from the command line only (S5).
    fn requested_policy(
        req: &RPCRequest,
        principal: &RpcAuthPrincipal,
    ) -> Result<Option<InstallPolicy>, RPCErrors> {
        let raw = req
            .params
            .get("options")
            .and_then(|options| options.get("policy"))
            .and_then(Value::as_str);
        let Some(raw) = raw else {
            return Ok(None);
        };
        let policy = parse_policy(raw)?;
        if policy == InstallPolicy::SystemInternal {
            return Err(RPCErrors::ReasonError(
                "SYSTEM_INTERNAL is the system's own install policy".to_string(),
            ));
        }
        Ok(is_cli_user_session(principal).then_some(policy))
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
                let (level, source) = if internal {
                    (
                        PikgSecurityLevel::System,
                        PikgSourceRecord {
                            kind: PikgSourceKind::System,
                            ..Default::default()
                        },
                    )
                } else {
                    let level = match signature.as_ref() {
                        Some(signature) => {
                            classify_signer(Some(signature), &signer_directory(&principal.username).await)
                        }
                        None => PikgSecurityLevel::Unsigned,
                    };
                    (level, metadata.source.clone())
                };
                let html = has_html_controls(&reader).await;
                let trust = assess(&reader.inspection().app_doc, html, level, signature, source.kind);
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
        let quota = self.staging_store.quota().await;
        let limit = buckyos_api::pikg_size_limit(kind, quota.principal_quota_bytes);
        let bytes = facts.size.unwrap_or(0);
        let size = PikgSizeCheck {
            bytes,
            limit_bytes: limit,
            exceeded: bytes > limit,
        };
        let caller_is_admin = principal.user_type.is_privileged();
        let mut blockers = Vec::new();
        if !caller_is_admin {
            blockers.push(PIKG_BLOCKER_ADMIN_REQUIRED.to_string());
        }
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
        require_install_admin(principal, Self::param_str(&req, "approved_plan_fingerprint").is_some())?;
        let (spec, record) = self.installation_and_record(&req, principal).await?;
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
        require_install_admin(principal, Self::param_str(&req, "approved_plan_fingerprint").is_some())?;
        let install_params = req
            .params
            .get("install_params")
            .filter(|value| value.is_object())
            .cloned()
            .ok_or_else(|| RPCErrors::ParseRequestError("install_params is required".to_string()))?;
        serde_json::from_value::<buckyos_api::InstallParams>(install_params.clone())
            .map_err(|error| RPCErrors::ParseRequestError(format!("invalid install_params: {error}")))?;
        let (spec, record) = self.installation_and_record(&req, principal).await?;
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

    #[test]
    fn only_an_administrator_installs_and_changes_need_sudo_or_the_command_line() {
        let desktop = |user_type, sudo| principal(user_type, "system:control-panel", true, sudo);
        assert_eq!(code(require_install_admin(&desktop(UserType::User, true), true)).as_deref(), Some("admin_required"));
        assert_eq!(code(require_install_admin(&desktop(UserType::Admin, false), false)), None);
        assert_eq!(code(require_install_admin(&desktop(UserType::Admin, false), true)).as_deref(), Some("sudo_required"));
        assert_eq!(code(require_install_admin(&desktop(UserType::Admin, true), true)), None);
        let cli = principal(UserType::Admin, "app:buckycli@alice", false, false);
        assert!(is_cli_user_session(&cli));
        assert_eq!(code(require_install_admin(&cli, true)), None);
        let app = principal(UserType::Admin, "app:notes@alice", false, true);
        assert_eq!(code(require_install_admin(&app, true)).as_deref(), Some("session_not_allowed"));
        let mut other_user_cli = principal(UserType::Admin, "app:buckycli@bob", false, false);
        other_user_cli.owner_user_id = "alice".to_string();
        assert!(!is_cli_user_session(&other_user_cli));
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
