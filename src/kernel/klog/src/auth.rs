use crate::providers::{InMemoryTrustProvider, KLogRequestClient, TrustProvider, TrustSnapshot};
use crate::{KNodeId, KRaftRef};
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use name_lib::DID;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const TOKEN_LIFETIME: u64 = 30;
const CLOCK_LEEWAY: u64 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KLogRole {
    Node,
    Admin,
    Read,
    Write,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KLogPrincipal {
    pub did: String,
    pub node_id: Option<KNodeId>,
    pub roles: BTreeSet<KLogRole>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KLogSecurityConfig {
    pub local_did: String,
    pub private_key_file: PathBuf,
    pub principals: Vec<KLogPrincipal>,
    #[serde(default)]
    pub replay: KLogReplayConfig,
}

#[derive(Clone)]
pub struct KLogSigner {
    did: String,
    audience: String,
    key: EncodingKey,
}

impl std::fmt::Debug for KLogSigner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KLogSigner")
            .field("did", &self.did)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RequestClaims {
    iss: String,
    aud: String,
    iat: u64,
    nbf: u64,
    exp: u64,
    jti: String,
    recipient: Option<KNodeId>,
    method: String,
    uri: String,
    body_sha256: String,
}

pub(crate) fn audience(cluster_id: &str, bootstrap_node_id: KNodeId) -> String {
    serde_json::to_string(&("klog-request-v1", cluster_id, bootstrap_node_id))
        .expect("serialize audience")
}

fn body_digest(body: &[u8]) -> String {
    format!("{:x}", Sha256::digest(body))
}

pub(crate) fn decoding_key(did: &str) -> Result<DecodingKey, String> {
    DID::from_str(did)
        .map_err(|e| format!("Invalid principal DID: {e}"))?
        .get_auth_key()
        .map(|(key, _)| key)
        .ok_or_else(|| "Klog principals must use an Ed25519 did:dev authentication key".into())
}

impl KLogSigner {
    pub fn from_pem(
        did: String,
        pem: &[u8],
        cluster_id: &str,
        bootstrap_node_id: KNodeId,
    ) -> Result<Self, String> {
        let key =
            EncodingKey::from_ed_pem(pem).map_err(|e| format!("Invalid klog private key: {e}"))?;
        let signer = Self {
            did,
            audience: audience(cluster_id, bootstrap_node_id),
            key,
        };
        let public = decoding_key(&signer.did)?;
        let token = signer.token(Method::GET.as_str(), "/", &[], Some(1))?;
        let mut validation = Validation::new(Algorithm::EdDSA);
        validation.set_audience(&[&signer.audience]);
        jsonwebtoken::decode::<RequestClaims>(&token, &public, &validation)
            .map_err(|_| "Klog private key does not match local_did".to_string())?;
        Ok(signer)
    }

    pub fn did(&self) -> &str {
        &self.did
    }

    pub fn token(
        &self,
        method: &str,
        uri: &str,
        body: &[u8],
        recipient: Option<KNodeId>,
    ) -> Result<String, String> {
        let now = jsonwebtoken::get_current_timestamp();
        let claims = RequestClaims {
            iss: self.did.clone(),
            aud: self.audience.clone(),
            iat: now,
            nbf: now,
            exp: now + TOKEN_LIFETIME,
            jti: uuid::Uuid::now_v7().to_string(),
            recipient,
            method: method.to_string(),
            uri: uri.to_string(),
            body_sha256: body_digest(body),
        };
        let mut header = Header::new(Algorithm::EdDSA);
        header.typ = Some("klog-request+jwt".into());
        header.kid = Some(self.did.clone());
        jsonwebtoken::encode(&header, &claims, &self.key)
            .map_err(|e| format!("Sign klog request: {e}"))
    }

    pub fn sign_request(
        &self,
        request: &mut reqwest::Request,
        recipient: Option<KNodeId>,
    ) -> Result<(), String> {
        let body = match request.body() {
            Some(body) => body
                .as_bytes()
                .ok_or("Streaming requests cannot be signed")?,
            None => &[],
        };
        let uri = match request.url().query() {
            Some(query) => format!("{}?{query}", request.url().path()),
            None => request.url().path().to_string(),
        };
        let token = self.token(request.method().as_str(), &uri, body, recipient)?;
        let mut value =
            header::HeaderValue::from_str(&format!("Bearer {token}")).map_err(|e| e.to_string())?;
        value.set_sensitive(true);
        request.headers_mut().insert(header::AUTHORIZATION, value);
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum KLogHttpError {
    #[error("{0}")]
    Http(#[from] reqwest::Error),
    #[error("{0}")]
    Auth(String),
    #[error("{0}")]
    Unavailable(String),
    #[error("Request deadline exceeded")]
    Deadline,
}

impl KLogHttpError {
    pub fn is_connect(&self) -> bool {
        matches!(self, Self::Http(error) if error.is_connect())
    }
    pub fn is_timeout(&self) -> bool {
        matches!(self, Self::Deadline) || matches!(self, Self::Http(error) if error.is_timeout())
    }
}

pub async fn send_request(
    builder: reqwest::RequestBuilder,
    signer: Option<&KLogSigner>,
    recipient: Option<KNodeId>,
) -> Result<reqwest::Response, KLogHttpError> {
    let (client, request) = builder.build_split();
    let mut request = request?;
    if let Some(signer) = signer {
        signer
            .sign_request(&mut request, recipient)
            .map_err(KLogHttpError::Auth)?;
    }
    Ok(client.execute(request).await?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KLogAccess {
    Raft,
    Forward,
    Admin,
    Client,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KLogReplayBudget {
    pub capacity: usize,
    pub per_principal: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KLogReplayConfig {
    pub raft: KLogReplayBudget,
    pub forward: KLogReplayBudget,
    pub admin: KLogReplayBudget,
    pub client: KLogReplayBudget,
}

impl Default for KLogReplayConfig {
    fn default() -> Self {
        Self {
            raft: KLogReplayBudget {
                capacity: 100_000,
                per_principal: 50_000,
            },
            forward: KLogReplayBudget {
                capacity: 100_000,
                per_principal: 50_000,
            },
            admin: KLogReplayBudget {
                capacity: 10_000,
                per_principal: 2_000,
            },
            client: KLogReplayBudget {
                capacity: 100_000,
                per_principal: 20_000,
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KLogReplayStats {
    pub budget: KLogReplayBudget,
    pub used: usize,
    pub admitted: u64,
    pub rejected: u64,
}

struct ReplayGuard {
    entries: HashMap<(String, String), KLogAccess>,
    expirations: BTreeMap<u64, Vec<(String, String)>>,
    principals: HashMap<(KLogAccess, String), usize>,
    stats: BTreeMap<KLogAccess, KLogReplayStats>,
}

impl ReplayGuard {
    fn new(config: &KLogReplayConfig) -> Result<Self, String> {
        let mut stats = BTreeMap::new();
        for (lane, budget) in [
            (KLogAccess::Raft, config.raft),
            (KLogAccess::Forward, config.forward),
            (KLogAccess::Admin, config.admin),
            (KLogAccess::Client, config.client),
        ] {
            if budget.capacity == 0
                || budget.per_principal == 0
                || budget.per_principal > budget.capacity
            {
                return Err(format!(
                    "Invalid replay budget for {lane:?}: require 0 < per_principal <= capacity"
                ));
            }
            stats.insert(
                lane,
                KLogReplayStats {
                    budget,
                    used: 0,
                    admitted: 0,
                    rejected: 0,
                },
            );
        }
        Ok(Self {
            entries: HashMap::new(),
            expirations: BTreeMap::new(),
            principals: HashMap::new(),
            stats,
        })
    }

    fn prune(&mut self, now: u64) {
        while self
            .expirations
            .first_key_value()
            .is_some_and(|(exp, _)| *exp < now)
        {
            let (_, keys) = self.expirations.pop_first().unwrap();
            for key in keys {
                if let Some(lane) = self.entries.remove(&key) {
                    self.stats.get_mut(&lane).unwrap().used -= 1;
                    let principal = (lane, key.0);
                    let count = self.principals.get_mut(&principal).unwrap();
                    *count -= 1;
                    if *count == 0 {
                        self.principals.remove(&principal);
                    }
                }
            }
        }
    }

    fn admit(
        &mut self,
        lane: KLogAccess,
        claims: &RequestClaims,
        now: u64,
    ) -> Result<(), (StatusCode, &'static str)> {
        self.prune(now);
        let key = (claims.iss.clone(), claims.jti.clone());
        let stats = self.stats.get_mut(&lane).unwrap();
        if self.entries.contains_key(&key) {
            stats.rejected = stats.rejected.saturating_add(1);
            return Err((StatusCode::UNAUTHORIZED, "Request credential already used"));
        }
        let principal = (lane, claims.iss.clone());
        let count = self.principals.get(&principal).copied().unwrap_or(0);
        if stats.used >= stats.budget.capacity || count >= stats.budget.per_principal {
            stats.rejected = stats.rejected.saturating_add(1);
            return Err((
                StatusCode::TOO_MANY_REQUESTS,
                "Credential replay budget exhausted",
            ));
        }
        self.entries.insert(key.clone(), lane);
        self.expirations
            .entry(claims.exp.saturating_add(CLOCK_LEEWAY))
            .or_default()
            .push(key);
        self.principals.insert(principal, count + 1);
        stats.used += 1;
        stats.admitted = stats.admitted.saturating_add(1);
        Ok(())
    }
}

#[derive(Debug)]
struct VerificationError {
    status: StatusCode,
    message: String,
}

impl From<String> for VerificationError {
    fn from(message: String) -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            message,
        }
    }
}

impl From<&str> for VerificationError {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

pub struct KLogAuth {
    local_node_id: KNodeId,
    audience: String,
    requests: KLogRequestClient,
    trust: Arc<dyn TrustProvider>,
    replay: Mutex<ReplayGuard>,
}

impl KLogAuth {
    pub fn from_config(
        config: &KLogSecurityConfig,
        cluster_id: &str,
        bootstrap_node_id: KNodeId,
        local_node_id: KNodeId,
    ) -> Result<Arc<Self>, String> {
        let pem = std::fs::read(&config.private_key_file)
            .map_err(|e| format!("Read klog private key file: {e}"))?;
        let signer = KLogSigner::from_pem(
            config.local_did.clone(),
            &pem,
            cluster_id,
            bootstrap_node_id,
        )?;
        let snapshot = TrustSnapshot::from_static_principals(
            cluster_id,
            bootstrap_node_id,
            0,
            None,
            &config.principals,
        )?;
        Self::from_providers(
            cluster_id,
            bootstrap_node_id,
            local_node_id,
            &config.replay,
            KLogRequestClient::default().with_signer(signer),
            Arc::new(InMemoryTrustProvider::new(snapshot)),
        )
    }

    pub fn from_providers(
        cluster_id: &str,
        bootstrap_node_id: KNodeId,
        local_node_id: KNodeId,
        replay: &KLogReplayConfig,
        requests: KLogRequestClient,
        trust: Arc<dyn TrustProvider>,
    ) -> Result<Arc<Self>, String> {
        let auth = Self {
            local_node_id,
            audience: audience(cluster_id, bootstrap_node_id),
            requests,
            trust,
            replay: Mutex::new(ReplayGuard::new(replay)?),
        };
        let snapshot = auth.trust_snapshot()?;
        if auth
            .requests
            .principal()
            .and_then(|did| snapshot.principal(did))
            .and_then(|p| p.node_id)
            != Some(local_node_id)
        {
            return Err("Local signing identity is not authorized for configured node_id".into());
        }
        Ok(Arc::new(auth))
    }

    pub fn request_client(&self) -> KLogRequestClient {
        self.requests.clone()
    }

    fn trust_snapshot(&self) -> Result<Arc<TrustSnapshot>, String> {
        let snapshot = self.trust.snapshot()?;
        snapshot.ensure_valid()?;
        if snapshot.audience != self.audience {
            return Err("Trust snapshot belongs to another cluster".into());
        }
        Ok(snapshot)
    }

    pub fn may_write(&self, did: &str) -> bool {
        self.trust_snapshot().ok().is_some_and(|snapshot| {
            snapshot.principal(did).is_some_and(|principal| {
                principal.roles.contains(&KLogRole::Write)
                    || principal.roles.contains(&KLogRole::Node)
            })
        })
    }

    pub fn has_node(&self, id: KNodeId) -> bool {
        self.trust_snapshot()
            .ok()
            .is_some_and(|snapshot| snapshot.has_node(id))
    }

    #[cfg(test)]
    fn verify(
        &self,
        headers: &HeaderMap,
        method: &Method,
        uri: &Uri,
        body: &[u8],
    ) -> Result<(KLogPrincipal, RequestClaims), String> {
        self.verify_snapshot(headers, method, uri, body)
            .map(|(principal, claims, _)| (principal, claims))
            .map_err(|error| error.message)
    }

    fn verify_snapshot(
        &self,
        headers: &HeaderMap,
        method: &Method,
        uri: &Uri,
        body: &[u8],
    ) -> Result<(KLogPrincipal, RequestClaims, Arc<TrustSnapshot>), VerificationError> {
        if headers.get_all(header::AUTHORIZATION).iter().count() != 1 {
            return Err("A single Authorization header is required".into());
        }
        let token = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or("Missing signed bearer credential")?;
        if token.len() > 8192 {
            return Err("Credential too large".into());
        }
        let header =
            jsonwebtoken::decode_header(token).map_err(|_| "Invalid request credential")?;
        if header.alg != Algorithm::EdDSA || header.typ.as_deref() != Some("klog-request+jwt") {
            return Err("Unsupported request credential".into());
        }
        let did = header
            .kid
            .as_ref()
            .ok_or("Credential has no signing key ID")?;
        let snapshot = self.trust_snapshot().map_err(|message| VerificationError {
            status: StatusCode::SERVICE_UNAVAILABLE,
            message,
        })?;
        let (principal, key) = snapshot.resolve(did).ok_or("Untrusted signing identity")?;
        let mut validation = Validation::new(Algorithm::EdDSA);
        validation.leeway = CLOCK_LEEWAY;
        validation.validate_nbf = true;
        validation.set_audience(&[&self.audience]);
        validation.set_issuer(&[did]);
        validation.set_required_spec_claims(&["exp", "nbf", "iss", "aud"]);
        let claims = jsonwebtoken::decode::<RequestClaims>(token, key, &validation)
            .map_err(|_| "Invalid or expired request credential")?
            .claims;
        let now = jsonwebtoken::get_current_timestamp();
        let discovery = method == Method::GET && uri.path() == "/klog/admin/cluster-state";
        if claims.iat > now + CLOCK_LEEWAY
            || claims.nbf != claims.iat
            || claims.exp <= claims.iat
            || claims.exp - claims.iat > TOKEN_LIFETIME
            || uuid::Uuid::parse_str(&claims.jti).is_err()
        {
            return Err("Invalid credential lifetime or request ID".into());
        }
        if claims.recipient != Some(self.local_node_id)
            && !(discovery && claims.recipient.is_none())
        {
            return Err("Credential recipient mismatch".into());
        }
        if claims.method != method.as_str()
            || claims.uri != uri.path_and_query().map(|v| v.as_str()).unwrap_or("/")
            || claims.body_sha256 != body_digest(body)
        {
            return Err("Signed request does not match method, URI or body".into());
        }
        Ok((principal.clone(), claims, snapshot))
    }

    fn admit_snapshot(
        &self,
        access: KLogAccess,
        principal: &KLogPrincipal,
        claims: &RequestClaims,
        verified: &Arc<TrustSnapshot>,
    ) -> Result<(), (StatusCode, &'static str)> {
        let current = self.trust_snapshot().map_err(|_| {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "Trust provider unavailable",
            )
        })?;
        if !Arc::ptr_eq(&current, verified) {
            return Err((
                StatusCode::SERVICE_UNAVAILABLE,
                "Trust changed before admission; sign a new request",
            ));
        }
        self.admit(access, principal, claims)
    }

    fn admit(
        &self,
        access: KLogAccess,
        principal: &KLogPrincipal,
        claims: &RequestClaims,
    ) -> Result<(), (StatusCode, &'static str)> {
        let lane = if access == KLogAccess::Admin
            && !principal.roles.contains(&KLogRole::Node)
            && !principal.roles.contains(&KLogRole::Admin)
        {
            KLogAccess::Client
        } else {
            access
        };
        self.replay
            .lock()
            .map_err(|_| {
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Credential replay guard unavailable",
                )
            })?
            .admit(lane, claims, jsonwebtoken::get_current_timestamp())
    }

    pub fn replay_stats(&self) -> Result<BTreeMap<KLogAccess, KLogReplayStats>, String> {
        let mut replay = self
            .replay
            .lock()
            .map_err(|_| "Credential replay guard unavailable")?;
        replay.prune(jsonwebtoken::get_current_timestamp());
        Ok(replay.stats.clone())
    }
}

#[derive(Clone)]
pub struct KLogAuthLayer {
    pub auth: Arc<KLogAuth>,
    pub raft: KRaftRef,
    pub health: Arc<crate::health::KLogHealth>,
    pub access: KLogAccess,
    pub body_limit: usize,
}

fn may_access(
    principal: &KLogPrincipal,
    access: KLogAccess,
    method: &Method,
    uri: &Uri,
    body: &[u8],
) -> bool {
    let has = |role| principal.roles.contains(&role);
    match access {
        KLogAccess::Raft | KLogAccess::Forward => has(KLogRole::Node),
        KLogAccess::Admin => {
            if method == Method::GET && uri.path() == "/klog/admin/cluster-state" {
                return true;
            }
            if has(KLogRole::Node)
                && method == Method::GET
                && ["/klog/admin/health", "/klog/admin/ready"].contains(&uri.path())
            {
                return true;
            }
            if has(KLogRole::Admin) {
                return true;
            }
            if has(KLogRole::Node)
                && ["/klog/admin/add-learner", "/klog/admin/promote-learner"].contains(&uri.path())
            {
                let query = reqwest::Url::parse(&format!("http://localhost{uri}"));
                return query.ok().is_some_and(|url| {
                    let ids: Vec<_> = url
                        .query_pairs()
                        .filter(|(k, _)| k == "node_id")
                        .map(|(_, v)| v.parse::<u64>().ok())
                        .collect();
                    ids == [principal.node_id]
                });
            }
            false
        }
        KLogAccess::Client => {
            let role = if uri.path() == crate::rpc::KLOG_JSON_RPC_PATH {
                match serde_json::from_slice::<serde_json::Value>(body)
                    .ok()
                    .and_then(|v| v.get("method").and_then(|v| v.as_str()).map(str::to_string))
                    .as_deref()
                {
                    Some(
                        crate::rpc::KLOG_RPC_METHOD_LOG_QUERY
                        | crate::rpc::KLOG_RPC_METHOD_META_QUERY,
                    ) => KLogRole::Read,
                    _ => KLogRole::Write,
                }
            } else if method == Method::GET {
                KLogRole::Read
            } else {
                KLogRole::Write
            };
            has(role)
        }
    }
}

fn rejection(status: StatusCode, message: &str) -> Response {
    warn!(
        "Klog request rejected: status={}, reason={}",
        status, message
    );
    let envelope = crate::error::KLogErrorEnvelope::from_http_status(
        status.as_u16(),
        message.to_string(),
        crate::error::generate_trace_id(),
    );
    let mut response = (status, axum::Json(envelope)).into_response();
    if status == StatusCode::TOO_MANY_REQUESTS {
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, "1".parse().unwrap());
    }
    response
}

pub async fn authenticate(
    State(layer): State<KLogAuthLayer>,
    request: Request,
    next: Next,
) -> Response {
    let (mut parts, body) = request.into_parts();
    let body = match to_bytes(body, layer.body_limit).await {
        Ok(body) => body,
        Err(_) => {
            return rejection(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Request body exceeds authentication limit",
            );
        }
    };
    let (principal, claims, snapshot) =
        match layer
            .auth
            .verify_snapshot(&parts.headers, &parts.method, &parts.uri, &body)
        {
            Ok(principal) => principal,
            Err(error) => return rejection(error.status, &error.message),
        };
    if !may_access(&principal, layer.access, &parts.method, &parts.uri, &body) {
        return rejection(
            StatusCode::FORBIDDEN,
            "Principal lacks permission for this operation",
        );
    }
    if matches!(layer.access, KLogAccess::Forward)
        && (parts.uri.path().starts_with("/klog/data/")
            || parts.uri.path().starts_with("/klog/meta/"))
    {
        let metrics = layer.raft.metrics().borrow().clone();
        if metrics.membership_config.log_id().is_some()
            && principal.node_id.is_none_or(|id| {
                metrics
                    .membership_config
                    .membership()
                    .get_node(&id)
                    .is_none()
            })
        {
            return rejection(StatusCode::FORBIDDEN, "Peer is not a cluster member");
        }
    }
    if let Some(sender) = parts.headers.get(crate::network::KLOG_FORWARDED_BY_HEADER)
        && (!matches!(layer.access, KLogAccess::Forward)
            || sender.to_str().ok().and_then(|v| v.parse::<u64>().ok()) != principal.node_id)
    {
        return rejection(
            StatusCode::FORBIDDEN,
            "Forwarded sender does not match authenticated peer",
        );
    }
    if let Err((status, message)) =
        layer
            .auth
            .admit_snapshot(layer.access, &principal, &claims, &snapshot)
    {
        return rejection(status, message);
    }
    if matches!(layer.access, KLogAccess::Client | KLogAccess::Forward)
        && let Some(reason) = layer.health.local_unavailable()
    {
        return rejection(StatusCode::SERVICE_UNAVAILABLE, &reason);
    }
    let audit = (layer.access == KLogAccess::Admin
        && parts.method == Method::POST
        && [
            "/klog/admin/add-learner",
            "/klog/admin/promote-learner",
            "/klog/admin/change-membership",
            "/klog/admin/remove-learner",
        ]
        .contains(&parts.uri.path()))
    .then(|| (principal.did.clone(), claims.jti.clone(), parts.uri.clone()));
    if let Some((actor, request_id, uri)) = &audit {
        info!("klog membership request: actor={actor:?}, request_id={request_id:?}, uri={uri:?}");
    }
    parts.extensions.insert(principal);
    let response = next.run(Request::from_parts(parts, Body::from(body))).await;
    if let Some((actor, request_id, uri)) = audit {
        info!(
            "klog membership response: actor={actor:?}, request_id={request_id:?}, uri={uri:?}, status={}",
            response.status()
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Arc<KLogAuth>, KLogSigner) {
        let (pem, jwk) = name_lib::generate_ed25519_key_pair();
        let did = name_lib::get_device_did_from_ed25519_jwk(&jwk).unwrap();
        let path = std::env::temp_dir().join(format!("klog_auth_{}.pem", uuid::Uuid::now_v7()));
        std::fs::write(&path, &pem).unwrap();
        let auth = KLogAuth::from_config(
            &KLogSecurityConfig {
                replay: Default::default(),
                local_did: did.clone(),
                private_key_file: path.clone(),
                principals: vec![KLogPrincipal {
                    did: did.clone(),
                    node_id: Some(1),
                    roles: BTreeSet::from([KLogRole::Node, KLogRole::Admin]),
                }],
            },
            "cluster-a",
            1,
            1,
        )
        .unwrap();
        std::fs::remove_file(path).unwrap();
        let signer = KLogSigner::from_pem(did, pem.as_bytes(), "cluster-a", 1).unwrap();
        (auth, signer)
    }

    fn headers(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        headers
    }

    #[test]
    fn signature_binds_request_and_rejects_replay() {
        let (auth, signer) = setup();
        let uri: Uri = "/klog/admin/remove-learner?node_id=2".parse().unwrap();
        let token = signer
            .token("POST", &uri.to_string(), b"body", Some(1))
            .unwrap();
        let h = headers(&token);
        assert!(auth.verify(&h, &Method::GET, &uri, b"body").is_err());
        assert!(
            auth.verify(&h, &Method::POST, &"/different".parse().unwrap(), b"body")
                .is_err()
        );
        assert!(auth.verify(&h, &Method::POST, &uri, b"tampered").is_err());
        let (principal, claims) = auth.verify(&h, &Method::POST, &uri, b"body").unwrap();
        auth.admit(KLogAccess::Admin, &principal, &claims).unwrap();
        assert_eq!(
            auth.admit(KLogAccess::Raft, &principal, &claims)
                .unwrap_err()
                .0,
            StatusCode::UNAUTHORIZED
        );
    }

    #[test]
    fn credentials_reject_wrong_cluster_recipient_key_and_lifetime() {
        let (auth, signer) = setup();
        let uri: Uri = "/klog/vote".parse().unwrap();
        let mut other_cluster = signer.clone();
        other_cluster.audience = audience("cluster-b", 1);
        let mut other_bootstrap = signer.clone();
        other_bootstrap.audience = audience("cluster-a", 2);
        for token in [
            signer.token("POST", "/klog/vote", b"", Some(2)).unwrap(),
            signer.token("POST", "/klog/vote", b"", None).unwrap(),
            other_cluster
                .token("POST", "/klog/vote", b"", Some(1))
                .unwrap(),
            other_bootstrap
                .token("POST", "/klog/vote", b"", Some(1))
                .unwrap(),
        ] {
            assert!(
                auth.verify(&headers(&token), &Method::POST, &uri, b"")
                    .is_err()
            );
        }
        let (other_pem, _) = name_lib::generate_ed25519_key_pair();
        assert!(
            KLogSigner::from_pem(signer.did.clone(), other_pem.as_bytes(), "cluster-a", 1).is_err()
        );
        let mut wrong_key = signer.clone();
        wrong_key.key = EncodingKey::from_ed_pem(other_pem.as_bytes()).unwrap();
        assert!(
            auth.verify(
                &headers(&wrong_key.token("POST", "/klog/vote", b"", Some(1)).unwrap()),
                &Method::POST,
                &uri,
                b""
            )
            .is_err()
        );
        let key = decoding_key(&signer.did).unwrap();
        let mut validation = Validation::new(Algorithm::EdDSA);
        validation.set_audience(&[&signer.audience]);
        let token = signer.token("POST", "/klog/vote", b"", Some(1)).unwrap();
        let claims = jsonwebtoken::decode::<RequestClaims>(&token, &key, &validation)
            .unwrap()
            .claims;
        for (iat, exp) in [
            (claims.iat - 100, claims.iat - 70),
            (claims.iat + 100, claims.iat + 130),
            (claims.iat, claims.iat + 300),
        ] {
            let changed = RequestClaims {
                iat,
                nbf: iat,
                exp,
                ..claims.clone()
            };
            let token = jsonwebtoken::encode(
                &jsonwebtoken::decode_header(&token).unwrap(),
                &changed,
                &signer.key,
            )
            .unwrap();
            assert!(
                auth.verify(&headers(&token), &Method::POST, &uri, b"")
                    .is_err()
            );
        }
    }

    #[test]
    fn role_boundaries_and_self_join() {
        let principal = |role| KLogPrincipal {
            did: "test".into(),
            node_id: if role == KLogRole::Node {
                Some(2)
            } else {
                None
            },
            roles: BTreeSet::from([role]),
        };
        let rpc: Uri = crate::rpc::KLOG_JSON_RPC_PATH.parse().unwrap();
        let read = br#"{"method":"klog.log.query"}"#;
        let write = br#"{"method":"klog.log.append"}"#;
        assert!(may_access(
            &principal(KLogRole::Read),
            KLogAccess::Client,
            &Method::POST,
            &rpc,
            read
        ));
        assert!(!may_access(
            &principal(KLogRole::Read),
            KLogAccess::Client,
            &Method::POST,
            &rpc,
            write
        ));
        assert!(!may_access(
            &principal(KLogRole::Write),
            KLogAccess::Client,
            &Method::POST,
            &rpc,
            read
        ));
        assert!(!may_access(
            &principal(KLogRole::Admin),
            KLogAccess::Raft,
            &Method::POST,
            &rpc,
            write
        ));
        assert!(!may_access(
            &principal(KLogRole::Node),
            KLogAccess::Admin,
            &Method::POST,
            &"/klog/admin/change-membership?voters=1,2".parse().unwrap(),
            b""
        ));
        for (query, expected) in [
            ("node_id=2", true),
            ("node_id=3", false),
            ("node_id=2&node_id=3", false),
        ] {
            assert_eq!(
                may_access(
                    &principal(KLogRole::Node),
                    KLogAccess::Admin,
                    &Method::POST,
                    &format!("/klog/admin/promote-learner?{query}")
                        .parse()
                        .unwrap(),
                    b""
                ),
                expected
            );
        }
    }
    #[test]
    fn replay_budgets_isolate_lanes_and_principals_without_evicting_live_tokens() {
        let (_, signer) = setup();
        let token = signer.token("GET", "/", b"", Some(1)).unwrap();
        let mut validation = Validation::new(Algorithm::EdDSA);
        validation.set_audience(&[&signer.audience]);
        let claims = jsonwebtoken::decode::<RequestClaims>(
            &token,
            &decoding_key(signer.did()).unwrap(),
            &validation,
        )
        .unwrap()
        .claims;
        let budget = KLogReplayBudget {
            capacity: 2,
            per_principal: 1,
        };
        let mut guard = ReplayGuard::new(&KLogReplayConfig {
            raft: budget,
            forward: budget,
            admin: budget,
            client: budget,
        })
        .unwrap();
        let now = claims.iat;
        guard.admit(KLogAccess::Client, &claims, now).unwrap();
        let mut second = claims.clone();
        second.jti = uuid::Uuid::now_v7().to_string();
        assert_eq!(
            guard.admit(KLogAccess::Client, &second, now).unwrap_err().0,
            StatusCode::TOO_MANY_REQUESTS
        );
        second.iss = "second-principal".into();
        guard.admit(KLogAccess::Client, &second, now).unwrap();
        let mut third = second.clone();
        third.iss = "third-principal".into();
        assert_eq!(
            guard.admit(KLogAccess::Client, &third, now).unwrap_err().0,
            StatusCode::TOO_MANY_REQUESTS
        );
        for lane in [KLogAccess::Raft, KLogAccess::Forward, KLogAccess::Admin] {
            let mut fresh = claims.clone();
            fresh.jti = uuid::Uuid::now_v7().to_string();
            guard.admit(lane, &fresh, now).unwrap();
            assert_eq!(
                guard.admit(lane, &claims, now).unwrap_err().0,
                StatusCode::UNAUTHORIZED
            );
        }
        guard.prune(claims.exp + CLOCK_LEEWAY);
        assert_eq!(guard.entries.len(), 5);
        guard.prune(claims.exp + CLOCK_LEEWAY + 1);
        assert!(guard.entries.is_empty());
        assert!(guard.principals.is_empty());
        assert!(guard.stats.values().all(|s| s.used == 0));
        third.exp += 100;
        guard
            .admit(KLogAccess::Client, &third, claims.exp + CLOCK_LEEWAY + 1)
            .unwrap();
    }

    #[test]
    fn concurrent_replays_admit_only_once_across_lanes() {
        let (auth, signer) = setup();
        let token = signer.token("GET", "/", b"", Some(1)).unwrap();
        let (principal, claims) = auth
            .verify(&headers(&token), &Method::GET, &"/".parse().unwrap(), b"")
            .unwrap();
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..32)
                .map(|index| {
                    let (auth, principal, claims) = (&auth, &principal, &claims);
                    scope.spawn(move || {
                        auth.admit(
                            if index % 2 == 0 {
                                KLogAccess::Raft
                            } else {
                                KLogAccess::Client
                            },
                            principal,
                            claims,
                        )
                    })
                })
                .collect();
            let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
            assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
            assert!(
                results
                    .iter()
                    .filter_map(|r| r.as_ref().err())
                    .all(|error| error.0 == StatusCode::UNAUTHORIZED)
            );
        });
    }

    #[test]
    fn discovery_from_business_principal_uses_client_budget() {
        let (auth, signer) = setup();
        let token = signer
            .token("GET", "/klog/admin/cluster-state", b"", Some(1))
            .unwrap();
        let (mut principal, claims) = auth
            .verify(
                &headers(&token),
                &Method::GET,
                &"/klog/admin/cluster-state".parse().unwrap(),
                b"",
            )
            .unwrap();
        principal.roles = BTreeSet::from([KLogRole::Read]);
        principal.node_id = None;
        auth.admit(KLogAccess::Admin, &principal, &claims).unwrap();
        let stats = auth.replay_stats().unwrap();
        assert_eq!(stats[&KLogAccess::Admin].used, 0);
        assert_eq!(stats[&KLogAccess::Client].used, 1);
        for path in [crate::health::HEALTH_PATH, crate::health::READY_PATH] {
            assert!(!may_access(
                &principal,
                KLogAccess::Admin,
                &Method::GET,
                &path.parse().unwrap(),
                b""
            ));
        }
    }

    #[test]
    fn invalid_replay_budgets_are_rejected() {
        for budget in [
            KLogReplayBudget {
                capacity: 0,
                per_principal: 0,
            },
            KLogReplayBudget {
                capacity: 1,
                per_principal: 2,
            },
            KLogReplayBudget {
                capacity: 1,
                per_principal: 0,
            },
        ] {
            assert!(
                ReplayGuard::new(&KLogReplayConfig {
                    client: budget,
                    ..Default::default()
                })
                .is_err()
            );
        }
    }
}

#[cfg(test)]
#[path = "providers/tests.rs"]
mod provider_tests;
