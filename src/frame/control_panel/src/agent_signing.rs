//! An Agent signs what it builds (PIKG round 2, the owner's answer of 2026-12-02). When an Agent installs a package
//! nobody here vouches for, the risk counts it as coming from outside; a package signed by one of the Zone's Agents
//! counts as self-signed. The Agent's private key stays in the Zone (`users/<owner>/agents/<agent>/key`, which its
//! runtime cannot read): `agent.sign_app_doc` signs an AppDoc for the calling Agent with that Agent's own key, never
//! with another's. Signing is vouching: every signature is logged with what was signed.

use crate::agent_mgr::{AgentKv, ZoneKv};
use crate::app_install_frontdoor::session_agent;
use crate::{ControlPanelServer, RpcAuthPrincipal};
use ::kRPC::{RPCErrors, RPCRequest, RPCResponse, RPCResult};
use buckyos_api::{
    agent_key_path, agent_spec_key, AgentId, AgentPermissionMode, AgentSpec, AppDoc,
};
use serde::Serialize;
use serde_json::Value;

pub(crate) const SIGN_APP_DOC_METHOD: &str = "agent.sign_app_doc";

fn refused(message: impl std::fmt::Display) -> RPCErrors {
    RPCErrors::NoPermission(format!("{SIGN_APP_DOC_METHOD}: {message}"))
}

/// `agent.sign_app_doc` → the `APPDOC.jwt` of the AppDoc it was given, signed by the calling Agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct AgentSignature {
    pub jwt: String,
    pub signer_did: String,
    /// `x` of the Agent's Ed25519 key (base64url), as `jwk.x` of the JWT header.
    pub public_key: String,
}

/// The Agent a session signs as, and its owner: the Agent's own session or its runtime's, read-write. Anyone else
/// signs with their own identity on their own machine.
pub(crate) fn signing_agent(principal: &RpcAuthPrincipal) -> Result<(AgentId, String), RPCErrors> {
    let Some(agent) = session_agent(principal) else {
        return Err(refused(
            "only an Agent signs with its own key here, and this session is not an Agent's; sign with your own identity (`buckyos pikg sign <pikg>`, or `--key <pem> --did <did>`)",
        ));
    };
    if principal.is_restricted() {
        return Err(refused("a restricted session signs nothing"));
    }
    if principal.agent_permission_mode != Some(AgentPermissionMode::ReadWrite) {
        return Err(refused(format!(
            "the read-only Agent {agent} signs and installs no package: its owner {}, or one of their read-write Agents, does it",
            principal.owner_user_id
        )));
    }
    let did = name_lib::DID::from_str(&agent)
        .map_err(|_| refused(format!("`{agent}` is not an Agent DID")))?;
    let agent_id = AgentId::from_agent_did(&did).map_err(refused)?;
    Ok((agent_id, principal.owner_user_id.clone()))
}

/// `app_doc` signed with the key of the Agent this spec describes: the key must be the one its AgentDocument names.
pub(crate) fn sign_as_agent(
    spec: &AgentSpec,
    private_key_pem: &str,
    app_doc: &Value,
) -> Result<AgentSignature, RPCErrors> {
    let invalid =
        |message: String| RPCErrors::ReasonError(format!("{SIGN_APP_DOC_METHOD}: {message}"));
    let public_key = spec
        .agent_doc
        .get_default_key()
        .and_then(|jwk| name_lib::get_x_from_jwk(&jwk).ok())
        .ok_or_else(|| {
            invalid(format!(
                "the AgentDocument of {} names no Ed25519 key",
                spec.agent_did.to_string()
            ))
        })?;
    let signer_did = spec.agent_did.to_string();
    let jwt = buckyos_api::pikg::sign_app_doc_jwt(app_doc, &signer_did, private_key_pem)
        .map_err(|error| invalid(error.to_string()))?;
    let (_, signature) =
        buckyos_api::pikg::verify_app_doc_jwt(&jwt).map_err(|error| invalid(error.to_string()))?;
    if signature.public_key != public_key {
        return Err(invalid(format!(
            "the key kept for {signer_did} is not the one its AgentDocument names; nothing was signed"
        )));
    }
    Ok(AgentSignature {
        jwt,
        signer_did,
        public_key,
    })
}

/// The signature of `app_doc` by the Agent `agent_id` of `owner`, with the key kept for it.
pub(crate) async fn agent_signature(
    kv: &dyn AgentKv,
    owner: &str,
    agent_id: &AgentId,
    app_doc: &Value,
) -> Result<AgentSignature, RPCErrors> {
    let unavailable = || {
        refused(format!(
            "{agent_id} is not an Agent of {owner} that can sign"
        ))
    };
    let spec_key = agent_spec_key(owner, agent_id);
    let spec: AgentSpec = match kv.get(&spec_key).await? {
        Some((raw, _)) => serde_json::from_str(&raw).map_err(|_| unavailable())?,
        None => return Err(unavailable()),
    };
    if spec.validate().is_err()
        || spec.agent_id != *agent_id
        || spec.binding.target_app_instance_id.owner_user_id() != owner
    {
        return Err(unavailable());
    }
    let (private_key_pem, _) = kv
        .get(&agent_key_path(owner, agent_id))
        .await?
        .ok_or_else(unavailable)?;
    sign_as_agent(&spec, &private_key_pem, app_doc)
}

impl ControlPanelServer {
    /// `agent.sign_app_doc { app_doc }` → `{ jwt, signer_did, public_key }`: the AppDoc (the object of `APPDOC.json`)
    /// signed by the calling read-write Agent with its own key, for `APPDOC.jwt` (`buckyos pikg sign` inside an Agent).
    pub(crate) async fn handle_agent_sign_app_doc(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let (agent_id, owner) = signing_agent(principal)?;
        let app_doc = req
            .params
            .get("app_doc")
            .filter(|value| value.is_object())
            .ok_or_else(|| {
                RPCErrors::ParseRequestError(
                    "app_doc (the object of APPDOC.json) is required".to_string(),
                )
            })?;
        let parsed: AppDoc = serde_json::from_value(app_doc.clone()).map_err(|error| {
            RPCErrors::ParseRequestError(format!("app_doc is not an AppDoc: {error}"))
        })?;
        let kv = ZoneKv::connect().await?;
        let signature = agent_signature(&kv, &owner, &agent_id, app_doc).await?;
        log::info!(
            "{SIGN_APP_DOC_METHOD}: {} (Agent of {owner}) signed {} {} ({})",
            signature.signer_did,
            parsed._base.name,
            parsed.version,
            parsed.app_did().to_string()
        );
        Ok(RPCResponse::new(
            RPCResult::Success(
                serde_json::to_value(&signature)
                    .map_err(|error| RPCErrors::ReasonError(error.to_string()))?,
            ),
            req.seq,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_mgr::tests::MemoryKv;
    use buckyos_api::{
        AgentServiceBinding, AppId, AppInstanceId, AppType, TokenPrincipalKind, UserType,
    };
    use buckyos_kit::KVAction;
    use name_lib::{AgentDocument, DID};
    use std::collections::HashMap;

    const OWNER: &str = "alice";
    const WRITER: &str = "writer.test.buckyos.io";
    const HELPER: &str = "helper.test.buckyos.io";

    fn spec_of(owner: &str, host: &str, public_key: jsonwebtoken::jwk::Jwk) -> AgentSpec {
        let agent_id = AgentId::parse(host).unwrap();
        let agent_did = agent_id.agent_did();
        let agent_doc = AgentDocument::new(agent_did.clone(), DID::new("bns", owner), public_key);
        let (agent_doc_object_id, _) = ndn_lib::build_named_object_by_json(
            "agentdoc",
            &serde_json::to_value(&agent_doc).unwrap(),
        );
        let spec = AgentSpec {
            schema_version: buckyos_api::AGENT_SPEC_SCHEMA_VERSION,
            agent_id: agent_id.clone(),
            agent_did: agent_did.clone(),
            agent_doc_object_id: agent_doc_object_id.clone(),
            agent_doc,
            binding: AgentServiceBinding {
                schema_version: buckyos_api::AGENT_SPEC_SCHEMA_VERSION,
                agent_did,
                agent_doc_object_id,
                target_app_instance_id: AppInstanceId::new(AppId::parse(host).unwrap(), owner)
                    .unwrap(),
                service_name: "agent".to_string(),
                generation: 1,
            },
            permission_mode: AgentPermissionMode::ReadWrite,
            generation: 1,
        };
        spec.validate().unwrap();
        spec
    }

    /// Two Agents of alice, each with its spec and private key kept in the Zone; returns their public keys.
    async fn zone_with_agents(kv: &MemoryKv) -> HashMap<&'static str, String> {
        let mut keys = HashMap::new();
        let mut actions = HashMap::new();
        for host in [WRITER, HELPER] {
            let (private_key, public_key) = name_lib::generate_ed25519_key_pair();
            let jwk: jsonwebtoken::jwk::Jwk = serde_json::from_value(public_key).unwrap();
            keys.insert(host, name_lib::get_x_from_jwk(&jwk).unwrap());
            let spec = spec_of(OWNER, host, jwk);
            let agent_id = AgentId::parse(host).unwrap();
            actions.insert(
                agent_spec_key(OWNER, &agent_id),
                KVAction::Create(serde_json::to_string(&spec).unwrap()),
            );
            actions.insert(
                agent_key_path(OWNER, &agent_id),
                KVAction::Create(private_key),
            );
        }
        kv.exec_tx(actions, None).await.unwrap();
        keys
    }

    fn agent_session(
        host: &str,
        kind: TokenPrincipalKind,
        mode: AgentPermissionMode,
    ) -> RpcAuthPrincipal {
        RpcAuthPrincipal {
            username: if kind == TokenPrincipalKind::Agent {
                AgentId::parse(host).unwrap().agent_did().to_string()
            } else {
                OWNER.to_string()
            },
            owner_user_id: OWNER.to_string(),
            authenticated_app_id: format!("app:{host}@{OWNER}"),
            user_type: UserType::Admin,
            owner_did: format!("did:bns:{OWNER}"),
            is_user_session: false,
            is_control_panel_session: false,
            principal_kind: kind,
            agent_permission_mode: Some(mode),
            session: crate::PrincipalSession::default(),
        }
    }

    /// A web site's AppDoc, its sub package's meta and payload, written under `root`.
    async fn site(root: &std::path::Path) -> (AppDoc, Value, std::path::PathBuf) {
        use flate2::{write::GzEncoder, Compression};
        use ndn_lib::{build_named_object_by_json, ChunkId, ChunkType, OBJ_TYPE_PKG};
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
        archive
            .append_data(&mut header, "index.html", &b"hello"[..])
            .unwrap();
        archive.into_inner().unwrap().finish().unwrap();
        let bytes = tokio::fs::read(&payload).await.unwrap();
        let owner = DID::new("bns", OWNER);
        let mut meta = package_lib::PackageMeta::new(
            "all.web.site.alice.bns.did",
            "0.1.0",
            OWNER,
            &owner,
            None,
        );
        meta.size = bytes.len() as u64;
        meta.content = ChunkId::from_mix_hash_result(
            bytes.len() as u64,
            &Sha256::digest(&bytes),
            ChunkType::Mix256,
        )
        .to_string();
        let meta_value = serde_json::to_value(meta).unwrap();
        let (meta_id, _) = build_named_object_by_json(OBJ_TYPE_PKG, &meta_value);
        let mut desc = buckyos_api::SubPkgDesc::new("all.web.site.alice.bns.did#0.1.0");
        desc.pkg_objid = Some(meta_id);
        let app = AppDoc::builder(AppType::Web, "site", "0.1.0", OWNER, &owner)
            .web_pkg(desc)
            .build()
            .unwrap();
        (app, meta_value, payload)
    }

    /// The site packaged with `jwt` as its `APPDOC.jwt`, read back with the system reader.
    async fn signed_package(
        root: &std::path::Path,
        jwt: &str,
    ) -> crate::pikg::PikgResult<crate::pikg::PikgReader> {
        let (app, meta_value, payload) = site(root).await;
        let (builder, _) = crate::pikg::PikgBuilder::new()
            .app_doc(&app)
            .unwrap()
            .app_doc_jwt(jwt)
            .add_package_meta_value(meta_value)
            .unwrap();
        let path = root.join("site.pikg");
        builder
            .add_payload_file("web", &payload)
            .unwrap()
            .write_to(&path)
            .await?;
        crate::pikg::PikgReader::open(&path, None).await
    }

    #[tokio::test]
    async fn an_agent_signs_with_its_own_key_and_the_reader_accepts_it() {
        let kv = MemoryKv::default();
        let keys = zone_with_agents(&kv).await;
        for kind in [TokenPrincipalKind::App, TokenPrincipalKind::Agent] {
            let writer = agent_session(WRITER, kind, AgentPermissionMode::ReadWrite);
            let (agent_id, owner) = signing_agent(&writer).unwrap();
            assert_eq!(
                (agent_id.as_str(), owner.as_str()),
                (WRITER, OWNER),
                "{kind:?}"
            );
            let root = std::env::temp_dir()
                .join(format!("r7-agent-sign-{}", uuid::Uuid::new_v4().simple()));
            let doc = serde_json::to_value(site(&root).await.0).unwrap();
            let signature = agent_signature(&kv, &owner, &agent_id, &doc).await.unwrap();
            assert_eq!(
                signature.signer_did,
                AgentId::parse(WRITER).unwrap().agent_did().to_string()
            );
            assert_eq!(signature.public_key, keys[WRITER], "the writer's own key");
            assert_ne!(
                signature.public_key, keys[HELPER],
                "never the other Agent's key"
            );

            let (claims, verified) = buckyos_api::pikg::verify_app_doc_jwt(&signature.jwt).unwrap();
            assert_eq!(claims, doc);
            assert_eq!(
                (verified.signer_did.as_str(), verified.public_key.as_str()),
                (signature.signer_did.as_str(), keys[WRITER].as_str())
            );
            let reader = signed_package(&root, &signature.jwt).await.unwrap();
            let read = reader.inspection().signature.clone().unwrap();
            assert_eq!(
                read,
                buckyos_api::pikg_trust::PikgSignature {
                    signer_did: signature.signer_did.clone(),
                    public_key: keys[WRITER].clone()
                }
            );
            let _ = tokio::fs::remove_dir_all(root).await;
        }
    }

    #[tokio::test]
    async fn read_only_agents_and_other_sessions_sign_nothing() {
        for kind in [TokenPrincipalKind::App, TokenPrincipalKind::Agent] {
            let error = signing_agent(&agent_session(WRITER, kind, AgentPermissionMode::ReadOnly))
                .unwrap_err()
                .to_string();
            assert!(error.contains("read-only Agent"), "{error}");
            let mut restricted = agent_session(WRITER, kind, AgentPermissionMode::ReadWrite);
            restricted.session.is_external = true;
            assert!(signing_agent(&restricted).is_err());
        }
        let mut user = agent_session(
            WRITER,
            TokenPrincipalKind::User,
            AgentPermissionMode::ReadWrite,
        );
        user.agent_permission_mode = None;
        user.authenticated_app_id = "app:buckycli@alice".to_string();
        user.is_user_session = true;
        let error = signing_agent(&user).unwrap_err().to_string();
        assert!(error.contains("not an Agent's"), "{error}");
    }

    #[tokio::test]
    async fn a_key_that_is_not_the_agents_signs_nothing() {
        let kv = MemoryKv::default();
        zone_with_agents(&kv).await;
        let writer = AgentId::parse(WRITER).unwrap();
        let helper = AgentId::parse(HELPER).unwrap();
        // the helper's key kept under the writer's name: the writer's AgentDocument names another key
        let helper_key = kv
            .get(&agent_key_path(OWNER, &helper))
            .await
            .unwrap()
            .unwrap()
            .0;
        let swapped =
            HashMap::from([(agent_key_path(OWNER, &writer), KVAction::Update(helper_key))]);
        kv.exec_tx(swapped, None).await.unwrap();
        let root =
            std::env::temp_dir().join(format!("r7-agent-key-{}", uuid::Uuid::new_v4().simple()));
        let doc = serde_json::to_value(site(&root).await.0).unwrap();
        let _ = tokio::fs::remove_dir_all(&root).await;
        let error = agent_signature(&kv, OWNER, &writer, &doc)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("nothing was signed"), "{error}");
        // bob has no such Agent
        assert!(agent_signature(&kv, "bob", &writer, &doc).await.is_err());
        let gone = AgentId::parse("gone.test.buckyos.io").unwrap();
        assert!(agent_signature(&kv, OWNER, &gone, &doc).await.is_err());
    }
}
