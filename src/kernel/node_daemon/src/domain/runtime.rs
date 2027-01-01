//! The domain of an activated node: `/kapi/node_daemon` for the settings page
//! (control_panel forwards, this node checks the caller again), the periodic
//! check, and the owner's notifications.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ::kRPC::{kRPC, RPCErrors, RPCHandler, RPCRequest, RPCResponse, RPCResult, RPCSessionToken};
use async_trait::async_trait;
use buckyos_api::{
    atomic_write, get_buckyos_api_runtime, notice_text, validate_verify_hub_token_claims,
    AuthTarget, DomainCertificateSource, DomainHosting, DomainHostingMode, NotifySendReq, SystemConfigError,
    TokenPrincipalKind, TokenUse, CONTROL_PANEL_SERVICE_UNIQUE_ID, DOMAIN_HOSTING_KEY,
    START_CONFIG_DOMAIN_HOSTING,
};
use buckyos_http_server::{
    serve_http_by_rpc_handler_with_limit, server_err, HttpServer, ServerError, ServerErrorCode,
    ServerResult, StreamInfo,
};
use buckyos_kit::buckyos_get_unix_timestamp;
use bytes::Bytes;
use cyfs_gateway_api::{SnClient, CONTROL_SERVER};
use http::{Method, Version};
use http_body_util::combinators::BoxBody;
use log::*;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::active_server::parse_secret_params;

use super::check::{CheckItem, CheckReport, DomainBinding, ItemStatus};
use super::plan::{DomainSetup, NetId};
use super::remote::{HostnameBinding, SnChallenge};
use super::service::{
    certificate_hosts, credential_of, install_domain, remove_credential, remove_other_credentials,
    run_challenge, ApplyCredential, ApplyResponse, ApplyStatus, ChallengeWriter, CommitRequest,
    DomainService, Trial,
};
use super::{DomainError, DomainResult};

pub const NODE_DAEMON_RPC_PATH: &str = "/kapi/node_daemon";
const MAX_REQUEST_BODY: usize = 2 * 1024 * 1024;
const FIRST_ROUND_DELAY: Duration = Duration::from_secs(180);
const ROUND_INTERVAL: Duration = Duration::from_secs(6 * 3600);
/// While something is wrong.
const PROBLEM_ROUND_INTERVAL: Duration = Duration::from_secs(3600);
/// A first failed issuance is usually gone by the next attempt.
const ISSUANCE_GRACE_SECS: u64 = 1800;
/// Renewing begins long before the expiry, also on laptops that are often offline.
const RENEWAL_GRACE_SECS: u64 = 24 * 3600;
const EXPIRY_WARNING_SECS: u64 = 14 * 24 * 3600;
/// An attempt this close counts as under way.
const ORDER_LEAD_SECS: u64 = 30;
const RENEWAL_FAILED: &str = "renewal_failed";
const CHECK_TRIAL_WAIT: Duration = Duration::from_secs(8);
const FULL_TRIAL_WAIT: Duration = Duration::from_secs(360);

/// What this node knows about itself.
#[derive(Clone, Debug)]
pub struct NodeFacts {
    pub hostname: String,
    pub net_id: String,
    pub public_ips: Vec<IpAddr>,
    pub owner_name: String,
    pub security_root: PathBuf,
    pub start_config: PathBuf,
    pub state_file: PathBuf,
}

/// The Zone around this node.
#[async_trait]
pub trait ZoneAccess: Send + Sync {
    async fn authorize(&self, token: Option<&str>, sudo: bool) -> Result<(), RPCErrors>;
    async fn hosting(&self) -> Result<Option<DomainHosting>, String>;
    async fn set_hosting(&self, hosting: &DomainHosting) -> Result<(), String>;
    async fn cert_status(&self) -> Result<Vec<Value>, String>;
    async fn restart_cert(&self, host: &str) -> Result<(), String>;
    /// Tells the Zone owner `domain.<notice>` of the notice texts, in their
    /// language; the id of the notification (the same one for the same `key`).
    async fn notify_owner(
        &self,
        notice: &str,
        vars: &[(&str, &str)],
        key: String,
    ) -> Result<String, String>;
    /// What a notification told the owner of is over: it is closed as resolved.
    async fn withdraw_notice(&self, notify_id: &str) -> Result<(), String>;
    fn binding(&self) -> Box<dyn DomainBinding>;
    fn sn_challenge(&self) -> Result<Arc<dyn ChallengeWriter>, String>;
}

#[derive(Debug, Deserialize)]
struct CertStatus {
    host: String,
    #[serde(default)]
    loaded: bool,
    #[serde(default)]
    not_after: Option<u64>,
    #[serde(default)]
    acme: Option<AcmeStatus>,
}

#[derive(Debug, Deserialize)]
struct AcmeStatus {
    state: String,
    #[serde(default)]
    last_error: Option<Value>,
    #[serde(default)]
    next_retry_at: Option<u64>,
}

/// Since when a problem is there: one notification each time it begins.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
struct Episodes {
    #[serde(default)]
    credential_rejected: Option<(String, u64)>,
    #[serde(default)]
    renewal_failed: Option<u64>,
}

#[derive(Default)]
struct RuntimeState {
    check: Option<CheckReport>,
    episodes: Episodes,
    /// Notifications of the problems that are there, by their key: withdrawn
    /// when the problem is over. Known again after a restart once the owner
    /// is told again.
    told: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyParams {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InspectCertificateParams {
    files: Vec<String>,
    #[serde(default)]
    pfx_password: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanParams {
    mode: DomainHostingMode,
    certificate: DomainCertificateSource,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyParams {
    mode: DomainHostingMode,
    certificate: DomainCertificateSource,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    fields: Option<BTreeMap<String, String>>,
    #[serde(default)]
    endpoint: Option<String>,
    #[serde(default)]
    credential_id: Option<String>,
    confirm: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VerifyParams {
    mode: DomainHostingMode,
    certificate: DomainCertificateSource,
    #[serde(default)]
    credential_id: Option<String>,
    #[serde(default)]
    certificate_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateParams {
    mode: DomainHostingMode,
    certificate: DomainCertificateSource,
    #[serde(default)]
    credential_id: Option<String>,
    #[serde(default)]
    certificate_id: Option<String>,
    accept_warnings: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RestartCertificateParams {
    host: String,
}

fn parse<T: DeserializeOwned>(params: Value) -> Result<T, RPCErrors> {
    parse_secret_params(params, "domain params")
}

fn domain_error(error: DomainError) -> RPCErrors {
    error.into_rpc_error("domain")
}

pub struct DomainRuntime {
    facts: NodeFacts,
    /// `None`: the Zone has no SN, so no custom domain of this kind either.
    service: Option<DomainService>,
    zone: Arc<dyn ZoneAccess>,
    state: Mutex<RuntimeState>,
    /// Updates and repairs do not interleave.
    writing: tokio::sync::Mutex<()>,
}

impl DomainRuntime {
    pub fn new(
        facts: NodeFacts,
        service: Option<DomainService>,
        zone: Arc<dyn ZoneAccess>,
    ) -> Self {
        let episodes = std::fs::read(&facts.state_file)
            .ok()
            .and_then(|content| serde_json::from_slice(&content).ok())
            .unwrap_or_default();
        Self {
            facts,
            service,
            zone,
            state: Mutex::new(RuntimeState {
                episodes,
                ..Default::default()
            }),
            writing: tokio::sync::Mutex::new(()),
        }
    }

    pub fn spawn(self: &Arc<Self>) {
        let runtime = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(FIRST_ROUND_DELAY).await;
            loop {
                let next = match runtime.round().await {
                    Ok(true) => ROUND_INTERVAL,
                    Ok(false) => PROBLEM_ROUND_INTERVAL,
                    Err(error) => {
                        warn!("domain check failed: {error}");
                        PROBLEM_ROUND_INTERVAL
                    }
                };
                tokio::time::sleep(next).await;
            }
        });
    }

    fn service(&self) -> DomainResult<&DomainService> {
        self.service
            .as_ref()
            .ok_or_else(|| DomainError::new("no_sn", "this Zone has no SN"))
    }

    fn setup(
        &self,
        domain: &str,
        mode: DomainHostingMode,
        certificate: DomainCertificateSource,
    ) -> DomainResult<DomainSetup> {
        let net_id = NetId::parse(&self.facts.net_id).ok_or_else(|| {
            DomainError::new("invalid_setup", format!("net_id {}", self.facts.net_id))
        })?;
        Ok(DomainSetup {
            domain: domain.to_string(),
            mode,
            certificate,
            net_id,
            public_ips: if net_id == NetId::Wan {
                self.facts.public_ips.clone()
            } else {
                Vec::new()
            },
            owner_name: self.facts.owner_name.clone(),
        })
    }

    async fn hosting(&self) -> DomainResult<DomainHosting> {
        self.zone
            .hosting()
            .await
            .map_err(|error| DomainError::new("system_config_unavailable", error))?
            .ok_or_else(|| DomainError::new("default_hostname", self.facts.hostname.clone()))
    }

    async fn run_check(&self, hosting: &DomainHosting, trial: Trial) -> DomainResult<CheckReport> {
        let setup = self.setup(&hosting.domain, hosting.mode, hosting.certificate)?;
        let binding = self.zone.binding();
        let report = self
            .service()?
            .check(
                &setup,
                Some(binding.as_ref()),
                hosting.credential_id.as_deref(),
                None,
                trial,
            )
            .await?;
        self.state.lock().unwrap().check = Some(report.clone());
        Ok(report)
    }

    async fn certificates(&self, hostname: &str) -> Vec<Value> {
        let hosts = certificate_hosts(hostname);
        match self.zone.cert_status().await {
            Ok(all) => all
                .into_iter()
                .filter(|status| {
                    status["host"]
                        .as_str()
                        .is_some_and(|host| hosts.iter().any(|known| known == host))
                })
                .collect(),
            Err(error) => {
                debug!("certificate status not available: {error}");
                Vec::new()
            }
        }
    }

    async fn status(&self) -> DomainResult<Value> {
        let hosting = self
            .zone
            .hosting()
            .await
            .map_err(|error| DomainError::new("system_config_unavailable", error))?;
        let certificates = self.certificates(&self.facts.hostname).await;
        let check = self.state.lock().unwrap().check.clone();
        let (check, mut problems) = match &hosting {
            None => (None, BTreeSet::new()),
            Some(hosting) => (check, self.problems(hosting, &certificates)),
        };
        // Nothing is renewed without Internet access, and nothing is wrong.
        if let (true, Some(service)) = (problems.contains(RENEWAL_FAILED), &self.service) {
            if !service.online().await {
                problems.remove(RENEWAL_FAILED);
            }
        }
        let credential = hosting
            .as_ref()
            .and_then(|hosting| {
                hosting
                    .credential_id
                    .as_ref()
                    .zip(hosting.provider.as_ref())
            })
            .map(|(id, provider)| json!({ "id": id, "provider": provider }));
        Ok(json!({
            "hosting": hosting,
            "hostname": self.facts.hostname,
            "net_id": self.facts.net_id,
            "certificates": certificates,
            "credential": credential,
            "check": check,
            "problems": problems,
        }))
    }

    /// Orders the certificate of a host again now, also after it was refused so
    /// often that the gateway stopped.
    async fn restart_certificate(&self, host: &str) -> DomainResult<Value> {
        let certificates = self.certificates(&self.facts.hostname).await;
        if !certificates
            .iter()
            .any(|status| status["host"] == host && status["acme"].is_object())
        {
            return Err(DomainError::new("certificate_not_automatic", host));
        }
        self.zone
            .restart_cert(host)
            .await
            .map_err(|error| DomainError::new("gateway_unavailable", error))?;
        info!("the certificate of {host} is ordered again on request");
        self.status().await
    }

    fn problems(&self, hosting: &DomainHosting, certificates: &[Value]) -> BTreeSet<&'static str> {
        let mut problems = BTreeSet::new();
        if let Some(id) = hosting.credential_id.as_deref() {
            let missing = self
                .service
                .as_ref()
                .is_some_and(|service| service.credential(id).is_err());
            if missing {
                problems.insert("credential_missing");
            }
            let rejected = matches!(
                &self.state.lock().unwrap().episodes.credential_rejected,
                Some((rejected, _)) if rejected == id
            );
            if rejected {
                problems.insert("credential_rejected");
            }
        }
        if hosting.uses_acme() && renewal_failure(hosting, certificates).is_some() {
            problems.insert(RENEWAL_FAILED);
        }
        problems
    }

    /// `Ok(true)`: nothing wrong.
    async fn round(&self) -> Result<bool, String> {
        let Some(hosting) = self.zone.hosting().await? else {
            return Ok(true);
        };
        let text = |error: DomainError| format!("[{}] {}", error.code, error.detail);
        let certificates = self.certificates(&hosting.domain).await;
        // Some services are written as a whole: not while the gateway writes.
        let busy = order_under_way(&hosting.domain, &certificates, buckyos_get_unix_timestamp());
        let repaired = if busy {
            Err(DomainError::new(
                "challenge_busy",
                "a certificate is being ordered",
            ))
        } else {
            let _writing = self.writing.lock().await;
            self.repair(&hosting).await
        };
        let rejected = match &repaired {
            Ok(Some(response)) => Some(
                response
                    .results
                    .iter()
                    .any(|result| result.code.as_deref() == Some("credential_rejected")),
            ),
            Ok(None) => Some(false),
            Err(error) => {
                warn!(
                    "repair DNS records of {} failed: {}",
                    hosting.domain,
                    text(error.clone())
                );
                None
            }
        };
        let challenge = Trial::Known(challenge_from_certificates(&hosting, &certificates));
        let report = self.run_check(&hosting, challenge).await.map_err(text)?;
        if report.is_offline() {
            info!(
                "this node is offline: {} is not judged before it is back",
                hosting.domain
            );
            return Ok(false);
        }
        self.follow_episodes(&hosting, rejected, &certificates)
            .await;
        Ok(report.ready
            && rejected == Some(false)
            && self.problems(&hosting, &certificates).is_empty())
    }

    /// DNS API only: writes what is missing. A name that holds something else
    /// is the user's to decide.
    async fn repair(&self, hosting: &DomainHosting) -> DomainResult<Option<ApplyResponse>> {
        let (DomainHostingMode::DnsApi, Some(id)) = (hosting.mode, hosting.credential_id.clone())
        else {
            return Ok(None);
        };
        let setup = self.setup(&hosting.domain, hosting.mode, hosting.certificate)?;
        let response = self
            .service()?
            .apply(&setup, ApplyCredential::Known(id), &[])
            .await?;
        for result in &response.results {
            match result.status {
                ApplyStatus::Written => {
                    info!(
                        "DNS record {} {:?} was missing and is written again",
                        result.name, result.ty
                    )
                }
                ApplyStatus::Failed => warn!(
                    "DNS record {} {:?} cannot be written: {}",
                    result.name,
                    result.ty,
                    result.code.as_deref().unwrap_or_default()
                ),
                _ => {}
            }
        }
        Ok(Some(response))
    }

    async fn follow_episodes(
        &self,
        hosting: &DomainHosting,
        rejected: Option<bool>,
        certificates: &[Value],
    ) {
        let now = buckyos_get_unix_timestamp();
        let failure = renewal_failure(hosting, certificates);
        let episodes = {
            let mut state = self.state.lock().unwrap();
            let episodes = &mut state.episodes;
            let id = hosting.credential_id.clone().unwrap_or_default();
            match rejected {
                Some(true) => {
                    if !matches!(&episodes.credential_rejected, Some((known, _)) if *known == id) {
                        episodes.credential_rejected = Some((id, now));
                    }
                }
                Some(false) => episodes.credential_rejected = None,
                None => {}
            }
            episodes.renewal_failed = match failure {
                Some(_) => episodes.renewal_failed.or(Some(now)),
                None => None,
            };
            episodes.clone()
        };
        self.save_episodes(&episodes);
        let domain = &hosting.domain;
        let mut notices = Vec::new();
        if let Some((id, since)) = &episodes.credential_rejected {
            notices.push((
                "credential",
                String::new(),
                format!("domain-credential-rejected:{id}:{since}"),
            ));
        }
        if let (Some(since), Some(failure)) = (episodes.renewal_failed, failure) {
            let expiring = failure
                .not_after
                .is_some_and(|not_after| not_after < now + EXPIRY_WARNING_SECS);
            let grace = if failure.covered_until > now + RENEWAL_GRACE_SECS {
                RENEWAL_GRACE_SECS
            } else {
                ISSUANCE_GRACE_SECS
            };
            if now >= since + grace {
                notices.push((
                    "renewal",
                    failure.message.clone(),
                    format!("domain-renewal-failed:{domain}:{since}"),
                ));
                if failure.stopped {
                    notices.push((
                        "stopped",
                        failure.message.clone(),
                        format!("domain-certificate-stopped:{domain}:{since}"),
                    ));
                }
                if expiring {
                    let not_after = failure.not_after.unwrap_or_default();
                    notices.push((
                        "expiring",
                        failure.message.clone(),
                        format!("domain-certificate-expiring:{domain}:{not_after}"),
                    ));
                }
            }
        }
        let mut current = BTreeSet::new();
        for (notice, cause, key) in notices {
            let vars = [("domain", domain.as_str()), ("cause", cause.as_str())];
            current.insert(key.clone());
            match self.zone.notify_owner(notice, &vars, key.clone()).await {
                Ok(notify_id) => {
                    self.state.lock().unwrap().told.insert(key, notify_id);
                }
                Err(error) => warn!("owner not told about the domain: {error}"),
            }
        }
        let over: Vec<(String, String)> = {
            let state = self.state.lock().unwrap();
            state
                .told
                .iter()
                .filter(|(key, _)| !current.contains(*key))
                .map(|(key, notify_id)| (key.clone(), notify_id.clone()))
                .collect()
        };
        for (key, notify_id) in over {
            match self.zone.withdraw_notice(&notify_id).await {
                Ok(()) => {
                    self.state.lock().unwrap().told.remove(&key);
                }
                Err(error) => warn!("domain notice {notify_id} not withdrawn: {error}"),
            }
        }
    }

    fn save_episodes(&self, episodes: &Episodes) {
        let Ok(content) = serde_json::to_vec(episodes) else {
            return;
        };
        if let Err(error) = atomic_write(&self.facts.state_file, &content) {
            warn!("save domain state failed: {error}");
        }
    }

    async fn apply(&self, params: ApplyParams) -> DomainResult<ApplyResponse> {
        let hosting = self.hosting().await?;
        let setup = self.setup(&hosting.domain, params.mode, params.certificate)?;
        let credential = match (params.provider, params.fields, params.credential_id) {
            (Some(provider), Some(fields), None) => {
                ApplyCredential::New(credential_of(provider, fields, params.endpoint))
            }
            (None, None, Some(id)) if params.endpoint.is_none() => ApplyCredential::Known(id),
            _ => {
                return Err(DomainError::new(
                    "invalid_setup",
                    "apply needs either provider and fields or credential_id",
                ))
            }
        };
        let _writing = self.writing.lock().await;
        self.service()?
            .apply(&setup, credential, &params.confirm)
            .await
    }

    async fn verify(&self, params: VerifyParams) -> DomainResult<CheckReport> {
        let hosting = self.hosting().await?;
        let setup = self.setup(&hosting.domain, params.mode, params.certificate)?;
        let credential_id = credential_in_use(&hosting, params.mode, params.credential_id);
        let binding = self.zone.binding();
        let trial = self.trial(&hosting, CHECK_TRIAL_WAIT).await;
        self.service()?
            .check(
                &setup,
                Some(binding.as_ref()),
                credential_id.as_deref(),
                params.certificate_id.as_deref(),
                trial,
            )
            .await
    }

    /// The gateway writes at the same name for its orders, in another process.
    async fn trial(&self, hosting: &DomainHosting, wait: Duration) -> Trial {
        let certificates = self.certificates(&hosting.domain).await;
        let now = buckyos_get_unix_timestamp();
        if order_under_way(&hosting.domain, &certificates, now) {
            Trial::Busy
        } else {
            Trial::Run(wait)
        }
    }

    async fn update(&self, params: UpdateParams) -> DomainResult<()> {
        let _writing = self.writing.lock().await;
        let current = self.hosting().await?;
        let service = self.service()?;
        let setup = self.setup(&current.domain, params.mode, params.certificate)?;
        let new_credential = params
            .credential_id
            .as_ref()
            .is_some_and(|id| current.credential_id.as_ref() != Some(id));
        let credential_id = credential_in_use(&current, params.mode, params.credential_id);
        let request = CommitRequest {
            setup: &setup,
            credential_id: credential_id.as_deref(),
            certificate_id: params.certificate_id.as_deref(),
            accept_warnings: params.accept_warnings,
        };
        let issuer = current.acme_issuer.clone();
        let refresh = current.mode == params.mode && current.certificate == params.certificate;
        let commit = if refresh {
            service
                .prepare_refresh(&request, new_credential, issuer)
                .await?
        } else {
            let binding = self.zone.binding();
            let trial = self.trial(&current, FULL_TRIAL_WAIT).await;
            service
                .prepare_commit(&request, Some(binding.as_ref()), issuer, trial)
                .await?
        };
        let starts_sn_acme = commit.hosting.mode == DomainHostingMode::Sn
            && commit.hosting.uses_acme()
            && !(current.mode == DomainHostingMode::Sn && current.uses_acme());
        if starts_sn_acme {
            let writer = self
                .zone
                .sn_challenge()
                .map_err(|error| DomainError::new("sn_challenge_failed", error))?;
            let trial = tokio::spawn(run_challenge(
                service.lookup.clone(),
                writer,
                current.domain.clone(),
                vec![service.names.name_server()],
                service.timing(),
            ));
            let failure = match trial.await {
                Ok(outcome) => outcome.failure.map(|f| format!("{}: {}", f.code, f.detail)),
                Err(error) => Some(error.to_string()),
            };
            if let Some(failure) = failure {
                return Err(DomainError::new("sn_challenge_failed", failure));
            }
        }

        let install_failed = |error: String| DomainError::new("install_failed", error);
        install_domain(&self.facts.security_root, service.certificates(), &commit)
            .map_err(install_failed)?;
        let saved = self.save_hosting(&commit.hosting).await;
        if let Err(error) = saved {
            let new_id = commit.hosting.credential_id.as_deref();
            if let Some(id) = new_id.filter(|id| current.credential_id.as_deref() != Some(*id)) {
                remove_credential(&self.facts.security_root, id);
            }
            return Err(install_failed(error));
        }
        remove_other_credentials(
            &self.facts.security_root,
            commit.hosting.credential_id.as_deref(),
        );
        let episodes = {
            let mut state = self.state.lock().unwrap();
            state.episodes = Episodes::default();
            state.check = None;
            state.episodes.clone()
        };
        self.save_episodes(&episodes);
        if commit.hosting.uses_acme() {
            self.restart_stopped_certificates(&commit.hosting.domain)
                .await;
        }
        info!(
            "domain {} is now hosted by {:?} with {:?} certificates",
            commit.hosting.domain, commit.hosting.mode, commit.hosting.certificate
        );
        Ok(())
    }

    /// What was refused before may be accepted with the new settings.
    async fn restart_stopped_certificates(&self, domain: &str) {
        let certificates = self.certificates(domain).await;
        for status in cert_statuses(domain, &certificates) {
            if !status.is_stopped() {
                continue;
            }
            if let Err(error) = self.zone.restart_cert(&status.host).await {
                warn!(
                    "order the certificate of {} again failed: {error}",
                    status.host
                );
            }
        }
    }

    /// `start_config.json` follows: a Zone that boots from it again starts
    /// with the same hosting.
    async fn save_hosting(&self, hosting: &DomainHosting) -> Result<(), String> {
        let previous = write_start_config_hosting(&self.facts.start_config, hosting)?;
        if let Err(error) = self.zone.set_hosting(hosting).await {
            if let Some(previous) = previous {
                if let Err(restore) = replace_file(&self.facts.start_config, &previous) {
                    warn!(
                        "restore {} failed: {restore}",
                        self.facts.start_config.display()
                    );
                }
            }
            return Err(error);
        }
        Ok(())
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value, RPCErrors> {
        fn value<T: Serialize>(result: DomainResult<T>) -> Result<Value, RPCErrors> {
            let result = result.map_err(domain_error)?;
            serde_json::to_value(result).map_err(|error| RPCErrors::ReasonError(error.to_string()))
        }
        match method {
            "domain.status" => {
                parse::<EmptyParams>(params)?;
                value(self.status().await)
            }
            "domain.check" => {
                parse::<EmptyParams>(params)?;
                let hosting = self.hosting().await.map_err(domain_error)?;
                let trial = self.trial(&hosting, CHECK_TRIAL_WAIT).await;
                value(self.run_check(&hosting, trial).await)
            }
            "domain.providers" => {
                parse::<EmptyParams>(params)?;
                self.hosting().await.map_err(domain_error)?;
                Ok(json!({ "providers": DomainService::list_providers() }))
            }
            "domain.inspect_certificate" => {
                let params: InspectCertificateParams = parse(params)?;
                let hosting = self.hosting().await.map_err(domain_error)?;
                let service = self.service().map_err(domain_error)?;
                value(
                    service
                        .inspect_certificate(&hosting.domain, &params.files, params.pfx_password)
                        .await,
                )
            }
            "domain.plan" => {
                let params: PlanParams = parse(params)?;
                let hosting = self.hosting().await.map_err(domain_error)?;
                let setup = self
                    .setup(&hosting.domain, params.mode, params.certificate)
                    .map_err(domain_error)?;
                value(self.service().map_err(domain_error)?.plan(&setup).await)
            }
            "domain.restart_certificate" => {
                let params: RestartCertificateParams = parse(params)?;
                value(self.restart_certificate(&params.host).await)
            }
            "domain.apply" => value(self.apply(parse(params)?).await),
            "domain.verify" => value(self.verify(parse(params)?).await),
            "domain.update" => {
                self.update(parse(params)?).await.map_err(domain_error)?;
                value(self.status().await)
            }
            _ => Err(RPCErrors::UnknownMethod(method.to_string())),
        }
    }
}

/// The stored token stays in use while the mode stays DNS API.
fn credential_in_use(
    current: &DomainHosting,
    mode: DomainHostingMode,
    given: Option<String>,
) -> Option<String> {
    given.or_else(|| {
        (mode == DomainHostingMode::DnsApi)
            .then(|| current.credential_id.clone())
            .flatten()
    })
}

fn cert_statuses(domain: &str, certificates: &[Value]) -> Vec<CertStatus> {
    let hosts = certificate_hosts(domain);
    certificates
        .iter()
        .filter_map(|status| serde_json::from_value::<CertStatus>(status.clone()).ok())
        .filter(|status| hosts.contains(&status.host))
        .collect()
}

/// The gateway is working on an order, so it may be writing at the challenge
/// name. Between two attempts it is not.
fn order_under_way(domain: &str, certificates: &[Value], now: u64) -> bool {
    cert_statuses(domain, certificates).iter().any(|status| {
        status.acme.as_ref().is_some_and(|acme| {
            matches!(acme.state.as_str(), "ordering" | "renewing")
                && acme
                    .next_retry_at
                    .is_none_or(|at| at <= now + ORDER_LEAD_SECS)
        })
    })
}

/// What the certificates tell about the challenge, without writing one.
fn challenge_from_certificates(hosting: &DomainHosting, certificates: &[Value]) -> CheckItem {
    const ID: &str = "challenge";
    if let Some(failure) = renewal_failure(hosting, certificates) {
        return CheckItem::fail(ID, RENEWAL_FAILED).detail(failure.message);
    }
    let statuses = cert_statuses(&hosting.domain, certificates);
    if order_under_way(&hosting.domain, certificates, buckyos_get_unix_timestamp()) {
        return CheckItem::waiting(ID, "challenge_busy");
    }
    if statuses.iter().any(|status| status.loaded) {
        return CheckItem::pass(ID);
    }
    CheckItem::new(ID, ItemStatus::Skipped, None)
}

impl CertStatus {
    fn is_stopped(&self) -> bool {
        self.acme
            .as_ref()
            .is_some_and(|acme| acme.state == "stopped")
    }
}

struct RenewalFailure {
    message: String,
    not_after: Option<u64>,
    /// 0 when one of the hosts has no certificate.
    covered_until: u64,
    /// The gateway does not order one of them any more.
    stopped: bool,
}

/// An uploaded certificate is never a failure (Q13).
fn renewal_failure(hosting: &DomainHosting, certificates: &[Value]) -> Option<RenewalFailure> {
    if !hosting.uses_acme() {
        return None;
    }
    let failing = cert_statuses(&hosting.domain, certificates)
        .into_iter()
        .filter_map(|status| {
            let stopped = status.is_stopped();
            let acme = status.acme.filter(|acme| acme.state != "manual")?;
            let error = acme.last_error?;
            let message = error["message"].as_str().unwrap_or_default().to_string();
            Some((status.host, message, status.not_after, stopped))
        })
        .collect::<Vec<_>>();
    let (host, message, ..) = failing.first()?;
    Some(RenewalFailure {
        message: format!("{host}: {}.", message.trim_end_matches('.')),
        not_after: failing
            .iter()
            .filter_map(|(_, _, not_after, _)| *not_after)
            .min(),
        covered_until: failing
            .iter()
            .map(|(_, _, not_after, _)| not_after.unwrap_or_default())
            .min()
            .unwrap_or_default(),
        stopped: failing.iter().any(|(.., stopped)| *stopped),
    })
}

/// Returns the previous content. Nothing to do on a node without the file.
fn write_start_config_hosting(
    path: &Path,
    hosting: &DomainHosting,
) -> Result<Option<Vec<u8>>, String> {
    let previous = match std::fs::read(path) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("read {} failed: {error}", path.display())),
    };
    let mut config: Value = serde_json::from_slice(&previous)
        .map_err(|error| format!("parse {} failed: {error}", path.display()))?;
    config[START_CONFIG_DOMAIN_HOSTING] = json!(hosting);
    let content = serde_json::to_vec_pretty(&config).map_err(|error| error.to_string())?;
    replace_file(path, &content)?;
    Ok(Some(previous))
}

/// Atomic; owner and permissions of the replaced file stay.
fn replace_file(path: &Path, content: &[u8]) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("replace {} failed: {error}", path.display());
    let metadata = std::fs::metadata(path).map_err(failed)?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let written = (|| {
        let mut options = std::fs::OpenOptions::new();
        options.create(true).truncate(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        std::io::Write::write_all(&mut file, content)?;
        file.sync_all()?;
        std::fs::set_permissions(&temp, metadata.permissions())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let own = std::fs::metadata(&temp)?;
            if (own.uid(), own.gid()) != (metadata.uid(), metadata.gid()) {
                std::os::unix::fs::chown(&temp, Some(metadata.uid()), Some(metadata.gid()))?;
            }
        }
        std::fs::rename(&temp, path)
    })();
    written.map_err(|error| {
        let _ = std::fs::remove_file(&temp);
        failed(error)
    })
}

/// A verify-hub session of the Zone owner on the control panel; changes also
/// need sudo.
pub fn check_caller(
    token: &RPCSessionToken,
    zone_owner: &str,
    sudo: bool,
) -> Result<(), RPCErrors> {
    let claims = validate_verify_hub_token_claims(token, TokenUse::Session)?;
    let from_control_panel = claims.principal_kind == TokenPrincipalKind::User
        && matches!(
            &claims.target,
            AuthTarget::System { service_id } if service_id.as_str() == CONTROL_PANEL_SERVICE_UNIQUE_ID
        );
    if !from_control_panel {
        return Err(RPCErrors::NoPermission(
            "the Zone domain needs a user's Control Panel session".to_string(),
        ));
    }
    if token.sub.as_deref().map(str::trim) != Some(zone_owner) {
        return Err(RPCErrors::NoPermission(
            "only the Zone owner manages the Zone domain".to_string(),
        ));
    }
    if sudo && !token.sudo {
        return Err(RPCErrors::NoPermission(
            "sudo permission is required to manage the Zone domain".to_string(),
        ));
    }
    Ok(())
}

fn needs_sudo(method: &str) -> bool {
    !matches!(method, "domain.status" | "domain.providers")
}

#[async_trait]
impl RPCHandler for DomainRuntime {
    async fn handle_rpc_call(
        &self,
        req: RPCRequest,
        ip_from: IpAddr,
    ) -> Result<RPCResponse, RPCErrors> {
        if !ip_from.to_canonical().is_loopback() {
            return Err(RPCErrors::NoPermission(
                "this service is for the local node".to_string(),
            ));
        }
        self.zone
            .authorize(req.token.as_deref(), needs_sudo(&req.method))
            .await?;
        let result = self.call(&req.method, req.params).await?;
        Ok(RPCResponse::new(RPCResult::Success(result), req.seq))
    }
}

#[async_trait]
impl HttpServer for DomainRuntime {
    async fn serve_request(
        &self,
        req: http::Request<BoxBody<Bytes, ServerError>>,
        info: StreamInfo,
    ) -> ServerResult<http::Response<BoxBody<Bytes, ServerError>>> {
        if *req.method() == Method::POST {
            return serve_http_by_rpc_handler_with_limit(req, info, self, MAX_REQUEST_BODY).await;
        }
        Err(server_err!(
            ServerErrorCode::BadRequest,
            "Method not allowed"
        ))
    }

    fn id(&self) -> String {
        "node-daemon-server".to_string()
    }

    fn http_version(&self) -> Version {
        Version::HTTP_11
    }

    fn http3_port(&self) -> Option<u16> {
        None
    }
}

/// [`ZoneAccess`] through the node's BuckyOS runtime.
pub struct RuntimeZone {
    pub owner_name: String,
    pub sn_url: Option<String>,
    /// Key DID and a fresh device token for the SN.
    pub sn_device: Arc<dyn Fn() -> Result<(String, String), String> + Send + Sync>,
}

const GATEWAY_RPC_TIMEOUT: Duration = Duration::from_secs(5);

impl RuntimeZone {
    fn sn_client(&self, token: Option<String>) -> Result<Arc<SnClient>, String> {
        let url = self.sn_url.as_deref().ok_or("this Zone has no SN")?;
        Ok(Arc::new(SnClient::new_krpc(url, token)))
    }
}

struct NoBinding;

#[async_trait]
impl DomainBinding for NoBinding {
    async fn bound(&self, _domain: &str) -> Result<bool, RPCErrors> {
        Err(RPCErrors::ReasonError("this Zone has no SN".to_string()))
    }

    async fn bind(&self, _domain: &str) -> Result<(), RPCErrors> {
        Err(RPCErrors::ReasonError("this Zone has no SN".to_string()))
    }
}

#[async_trait]
impl ZoneAccess for RuntimeZone {
    async fn authorize(&self, token: Option<&str>, sudo: bool) -> Result<(), RPCErrors> {
        let token = token
            .ok_or_else(|| RPCErrors::InvalidToken("missing caller session token".to_string()))?;
        let runtime = get_buckyos_api_runtime()?;
        let verified = runtime.verify_trusted_session_token(token).await?;
        let owner = runtime
            .get_system_config_client()
            .await?
            .get_zone_owner_user_id()
            .await
            .map_err(|error| RPCErrors::ReasonError(error.to_string()))?;
        check_caller(&verified, owner.as_str(), sudo)
    }

    async fn hosting(&self) -> Result<Option<DomainHosting>, String> {
        let client = get_buckyos_api_runtime()
            .map_err(|error| error.to_string())?
            .get_system_config_client()
            .await
            .map_err(|error| error.to_string())?;
        match client.get(DOMAIN_HOSTING_KEY).await {
            Ok(value) => DomainHosting::parse(&value.value)
                .map(Some)
                .map_err(|error| format!("invalid {DOMAIN_HOSTING_KEY}: {error}")),
            Err(SystemConfigError::KeyNotFound(_)) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    async fn set_hosting(&self, hosting: &DomainHosting) -> Result<(), String> {
        let content = serde_json::to_string(hosting).map_err(|error| error.to_string())?;
        get_buckyos_api_runtime()
            .map_err(|error| error.to_string())?
            .get_system_config_client()
            .await
            .map_err(|error| error.to_string())?
            .set(DOMAIN_HOSTING_KEY, &content)
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    async fn cert_status(&self) -> Result<Vec<Value>, String> {
        let token = crate::gateway_tunnel_probe::build_local_gateway_token()
            .ok_or("no gateway control token")?;
        let client = kRPC::new(CONTROL_SERVER, Some(token));
        let result = tokio::time::timeout(
            GATEWAY_RPC_TIMEOUT,
            client.call("get_cert_status", json!({})),
        )
        .await
        .map_err(|_| "get_cert_status timed out".to_string())?
        .map_err(|error| error.to_string())?;
        result["hosts"]
            .as_array()
            .cloned()
            .ok_or_else(|| "get_cert_status returned no hosts".to_string())
    }

    async fn restart_cert(&self, host: &str) -> Result<(), String> {
        let token = crate::gateway_tunnel_probe::build_local_gateway_token()
            .ok_or("no gateway control token")?;
        let client = kRPC::new(CONTROL_SERVER, Some(token));
        tokio::time::timeout(
            GATEWAY_RPC_TIMEOUT,
            client.call("restart_cert_order", json!({ "host": host })),
        )
        .await
        .map_err(|_| "restart_cert_order timed out".to_string())?
        .map(|_| ())
        .map_err(|error| error.to_string())
    }

    async fn notify_owner(
        &self,
        notice: &str,
        vars: &[(&str, &str)],
        key: String,
    ) -> Result<String, String> {
        let runtime = get_buckyos_api_runtime().map_err(|error| error.to_string())?;
        let config = runtime
            .get_system_config_client()
            .await
            .map_err(|error| error.to_string())?;
        let owner = config
            .get_zone_owner_user_id()
            .await
            .map_err(|error| error.to_string())?;
        let locale = config.get_user_locale(&owner).await;
        let mut notice = NotifySendReq::notice(
            owner,
            notice_text(locale, &format!("domain.{notice}"), vars),
            notice_text(locale, &format!("domain.{notice}_text"), vars),
            key,
        );
        notice.source = Some(buckyos_api::NotifySource {
            link: Some("/app/settings/zone".into()),
            ..Default::default()
        });
        runtime
            .get_msg_center_client()
            .await
            .map_err(|error| error.to_string())?
            .notify_send(notice)
            .await
            .map(|view| view.notify_id)
            .map_err(|error| error.to_string())
    }

    async fn withdraw_notice(&self, notify_id: &str) -> Result<(), String> {
        get_buckyos_api_runtime()
            .map_err(|error| error.to_string())?
            .get_msg_center_client()
            .await
            .map_err(|error| error.to_string())?
            .notify_cancel(notify_id, Some("resolved".into()))
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn binding(&self) -> Box<dyn DomainBinding> {
        match self.sn_client(None) {
            Ok(sn) => Box::new(HostnameBinding {
                sn,
                owner_name: self.owner_name.clone(),
            }),
            Err(_) => Box::new(NoBinding),
        }
    }

    fn sn_challenge(&self) -> Result<Arc<dyn ChallengeWriter>, String> {
        let (device_did, token) = (self.sn_device)()?;
        Ok(Arc::new(SnChallenge {
            sn: self.sn_client(Some(token))?,
            device_did,
        }))
    }
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;
