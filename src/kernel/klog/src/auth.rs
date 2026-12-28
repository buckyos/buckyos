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
const REPLAY_LIMIT: usize = 100_000;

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

fn audience(cluster_id: &str, bootstrap_node_id: KNodeId) -> String {
    serde_json::to_string(&("klog-request-v1", cluster_id, bootstrap_node_id))
        .expect("serialize audience")
}

fn body_digest(body: &[u8]) -> String {
    format!("{:x}", Sha256::digest(body))
}

fn decoding_key(did: &str) -> Result<DecodingKey, String> {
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
}

impl KLogHttpError {
    pub fn is_connect(&self) -> bool {
        matches!(self, Self::Http(error) if error.is_connect())
    }
    pub fn is_timeout(&self) -> bool {
        matches!(self, Self::Http(error) if error.is_timeout())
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

#[derive(Default)]
struct ReplayGuard {
    entries: HashMap<(String, String), u64>,
    pruned_at: u64,
}

pub struct KLogAuth {
    local_node_id: KNodeId,
    audience: String,
    signer: KLogSigner,
    principals: BTreeMap<String, (KLogPrincipal, DecodingKey)>,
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
        let mut principals = BTreeMap::new();
        let mut nodes = BTreeSet::new();
        for principal in &config.principals {
            let key = decoding_key(&principal.did)?;
            if principal.roles.is_empty()
                || principal.roles.contains(&KLogRole::Node) != principal.node_id.is_some()
            {
                return Err(
                    "Node role requires a node_id; non-node principals must not have a node_id"
                        .into(),
                );
            }
            if let Some(id) = principal.node_id
                && (id == 0 || !nodes.insert(id))
            {
                return Err("Duplicate or invalid node identity in security.principals".into());
            }
            if principals
                .insert(principal.did.clone(), (principal.clone(), key))
                .is_some()
            {
                return Err("Duplicate DID in security.principals".into());
            }
        }
        if !principals
            .values()
            .any(|(p, _)| p.roles.contains(&KLogRole::Admin))
            || !nodes.contains(&bootstrap_node_id)
        {
            return Err(
                "Security configuration must authorize an administrator and the bootstrap node"
                    .into(),
            );
        }
        if principals
            .get(&config.local_did)
            .and_then(|(p, _)| p.node_id)
            != Some(local_node_id)
        {
            return Err("Local signing identity is not authorized for configured node_id".into());
        }
        Ok(Arc::new(Self {
            local_node_id,
            audience: audience(cluster_id, bootstrap_node_id),
            signer,
            principals,
            replay: Mutex::new(ReplayGuard::default()),
        }))
    }

    pub fn signer(&self) -> KLogSigner {
        self.signer.clone()
    }
    pub fn has_node(&self, id: KNodeId) -> bool {
        self.principals.values().any(|(p, _)| p.node_id == Some(id))
    }

    fn verify(
        &self,
        headers: &HeaderMap,
        method: &Method,
        uri: &Uri,
        body: &[u8],
    ) -> Result<KLogPrincipal, String> {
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
        let (principal, key) = self
            .principals
            .get(did)
            .ok_or("Untrusted signing identity")?;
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
        let mut replay = self
            .replay
            .lock()
            .map_err(|_| "Credential replay guard unavailable")?;
        if now > replay.pruned_at {
            replay
                .entries
                .retain(|_, exp| exp.saturating_add(CLOCK_LEEWAY) >= now);
            replay.pruned_at = now;
        }
        if replay
            .entries
            .contains_key(&(did.clone(), claims.jti.clone()))
        {
            return Err("Request credential already used".into());
        }
        if replay.entries.len() >= REPLAY_LIMIT {
            return Err("Credential replay guard is full".into());
        }
        replay.entries.insert((did.clone(), claims.jti), claims.exp);
        Ok(principal.clone())
    }
}

#[derive(Clone, Copy)]
pub enum KLogAccess {
    Peer,
    Admin,
    Client,
}

#[derive(Clone)]
pub struct KLogAuthLayer {
    pub auth: Arc<KLogAuth>,
    pub raft: KRaftRef,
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
        KLogAccess::Peer => has(KLogRole::Node),
        KLogAccess::Admin => {
            if method == Method::GET && uri.path() == "/klog/admin/cluster-state" {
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
        "Klog authentication rejected request: status={}, reason={}",
        status, message
    );
    let envelope = crate::error::KLogErrorEnvelope::from_http_status(
        status.as_u16(),
        message.to_string(),
        crate::error::generate_trace_id(),
    );
    (status, axum::Json(envelope)).into_response()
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
    let principal = match layer
        .auth
        .verify(&parts.headers, &parts.method, &parts.uri, &body)
    {
        Ok(principal) => principal,
        Err(error) => return rejection(StatusCode::UNAUTHORIZED, &error),
    };
    if !may_access(&principal, layer.access, &parts.method, &parts.uri, &body) {
        return rejection(
            StatusCode::FORBIDDEN,
            "Principal lacks permission for this operation",
        );
    }
    if matches!(layer.access, KLogAccess::Peer)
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
        && (!matches!(layer.access, KLogAccess::Peer)
            || sender.to_str().ok().and_then(|v| v.parse::<u64>().ok()) != principal.node_id)
    {
        return rejection(
            StatusCode::FORBIDDEN,
            "Forwarded sender does not match authenticated peer",
        );
    }
    parts.extensions.insert(principal);
    next.run(Request::from_parts(parts, Body::from(body))).await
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
        assert!(auth.verify(&h, &Method::POST, &uri, b"body").is_ok());
        assert!(
            auth.verify(&h, &Method::POST, &uri, b"body")
                .unwrap_err()
                .contains("already used")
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
            KLogAccess::Peer,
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
}
