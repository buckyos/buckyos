//! Publishing the App DID of a package put on the shelf (notepads/shelf-publish-app-did-todo.md §2): other Zones then
//! resolve `(App DID, "app")` to this AppDoc and can check who published it.
//!
//! The Zone's resolver answers child names of the Zone from its control-plane registration
//! `resolver/cache/<App DID>/app/{doc,state}` (sys_config_service `zone_did_resolver.rs`); this module writes it, the
//! way msg-center publishes group DIDs (`group_publication.rs`):
//! - only direct child names of this Zone's DID whose AppDoc `owner` is that DID;
//! - the document is the package's AppDoc JSON unchanged, signed by this OOD (Zone custody), so its object ID is the
//!   package's and other Zones verify it through the OOD's device document;
//! - the document version is `exp` minus the five-year document lifetime (`pikg build` sets `exp` to build time plus
//!   five years); the DID only moves forward to a later version.

use buckyos_api::{app_did_not_published as reason, AppDidPublication, AppDoc, DeviceSigner, SystemConfigClient, SystemConfigError, OBJ_TYPE_APP_DOC};
use buckyos_kit::KVAction;
use name_lib::{EncodedDocument, DID, DEFAULT_EXPIRE_TIME};
use ndn_lib::{build_named_object_by_json, ObjId};
use serde_json::{json, Value};
use std::collections::HashMap;

pub(crate) const APP_DOC_TYPE: &str = "app";

/// An AppDoc built some other way than `pikg build` (the Rust builder's default `exp` is one year) derives a version
/// from `exp` that lies in the past; more than a year before its `last_update_time` the order is not reliable.
const EXP_TOLERANCE_SECS: u64 = 365 * 24 * 3600;

/// Publications of this Control Panel are serialized: read the registration, compare, write.
static PUBLICATION_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// `resolver/cache/<escaped App DID>/app`: the escaping is the resolver's (`'%'` → `%25`, `'/'` → `%2F`).
pub(crate) fn registration_base(app_did: &DID) -> String {
    let did = app_did.to_string().replace('%', "%25").replace('/', "%2F");
    format!("resolver/cache/{did}/{APP_DOC_TYPE}")
}

/// The document version of an AppDoc: `exp` minus the document lifetime, as name-client and the Zone resolver derive
/// it for documents without `iat`.
pub(crate) fn document_version(app_doc: &AppDoc) -> u64 {
    app_doc._base.exp.saturating_sub(DEFAULT_EXPIRE_TIME)
}

/// The AppDoc the App DID names now: its object ID and document version.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CurrentAppDid {
    pub app_doc_object_id: ObjId,
    pub document_version: u64,
}

fn decode_registered_doc(raw: &str) -> Result<CurrentAppDid, String> {
    let value = EncodedDocument::from_str(raw.to_string())
        .and_then(|doc| doc.to_json_value())
        .map_err(|error| format!("registered document is unreadable: {error}"))?;
    let version = value
        .get("iat")
        .and_then(Value::as_u64)
        .or_else(|| value.get("exp").and_then(Value::as_u64).map(|exp| exp.saturating_sub(DEFAULT_EXPIRE_TIME)))
        .ok_or_else(|| "registered document has neither iat nor exp".to_string())?;
    Ok(CurrentAppDid {
        app_doc_object_id: build_named_object_by_json(OBJ_TYPE_APP_DOC, &value).0,
        document_version: version,
    })
}

async fn read_optional(client: &SystemConfigClient, key: &str) -> Result<Option<String>, String> {
    match client.get(key).await {
        Ok(value) => Ok(Some(value.value)),
        Err(SystemConfigError::KeyNotFound(_)) => Ok(None),
        Err(error) => Err(format!("read {key}: {error}")),
    }
}

/// The active AppDoc registered for the App DID, if any.
pub(crate) async fn current_app_did(client: &SystemConfigClient, app_did: &DID) -> Result<Option<CurrentAppDid>, String> {
    let base = registration_base(app_did);
    let Some(state) = read_optional(client, &format!("{base}/state")).await? else {
        return Ok(None);
    };
    let state: Value = serde_json::from_str(&state).map_err(|error| format!("{base}/state is not JSON: {error}"))?;
    if state.get("document_status").and_then(Value::as_str) != Some("active") {
        return Ok(None);
    }
    match read_optional(client, &format!("{base}/doc")).await? {
        Some(doc) => decode_registered_doc(&doc).map(Some),
        None => Ok(None),
    }
}

/// Where the App DID stands against this AppDoc, before anything is signed or written.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Decision {
    Publish,
    /// The App DID names this AppDoc already.
    Current,
    Refuse(&'static str),
}

/// §2.2 and §2.4: the App DID belongs to this Zone and the AppDoc's owner is the Zone; its version is standard and
/// later than the one the DID names.
pub(crate) fn decide(
    zone_did: &DID,
    app_doc: &AppDoc,
    app_doc_object_id: &ObjId,
    current: Option<&CurrentAppDid>,
) -> Decision {
    let app_did = app_doc.app_did();
    if app_did.upper_did().as_ref() != Some(zone_did) {
        return Decision::Refuse(reason::NOT_IN_ZONE);
    }
    if app_doc._base.owner != *zone_did {
        return Decision::Refuse(reason::OWNER_MISMATCH);
    }
    if let Some(current) = current {
        if current.app_doc_object_id == *app_doc_object_id {
            return Decision::Current;
        }
    }
    let version = document_version(app_doc);
    if version.saturating_add(EXP_TOLERANCE_SECS) < app_doc._base.last_update_time {
        return Decision::Refuse(reason::EXP_NOT_STANDARD);
    }
    match current {
        Some(current) if version < current.document_version => Decision::Refuse(reason::OLDER_THAN_PUBLISHED),
        Some(current) if version == current.document_version => Decision::Refuse(reason::CONFLICTS_WITH_PUBLISHED),
        _ => Decision::Publish,
    }
}

/// The registration that makes the Zone resolver answer `(App DID, "app")`: the AppDoc signed by the OOD and an active
/// state. Only the `app` slot: the `did` slot of the name is not touched.
pub(crate) fn registration(
    app_did: &DID,
    zone_did: &DID,
    app_doc_value: &Value,
    version: u64,
    signer: &DeviceSigner,
    now: u64,
) -> Result<HashMap<String, KVAction>, String> {
    let jwt = signer.sign(app_doc_value).map_err(|error| error.to_string())?;
    let state = json!({
        "document_status": "active",
        "doc_type": APP_DOC_TYPE,
        "document_version": version,
        "effective_owner": zone_did.to_string(),
        "updated_by": "control-panel",
        "updated_at": now,
    });
    let base = registration_base(app_did);
    Ok(HashMap::from([
        (format!("{base}/doc"), KVAction::Update(jwt)),
        (format!("{base}/state"), KVAction::Update(state.to_string())),
    ]))
}

/// Publish the App DID of a shelved package (T1). Never fails the caller: what did not happen is in the result.
pub(crate) async fn publish_with(
    client: &SystemConfigClient,
    zone_did: &DID,
    signer: Option<&DeviceSigner>,
    app_doc: &AppDoc,
    app_doc_value: &Value,
    app_doc_object_id: &ObjId,
) -> AppDidPublication {
    let app_did = app_doc.app_did().clone();
    let version = document_version(app_doc);
    let mut publication = AppDidPublication {
        app_did: app_did.clone(),
        published: false,
        reason: None,
        detail: None,
        document_version: Some(version),
        current_version: None,
    };
    let refuse = |mut publication: AppDidPublication, code: &str, detail: Option<String>| {
        publication.reason = Some(code.to_string());
        publication.detail = detail;
        publication
    };
    // Out of this Zone: nothing to read.
    if let Decision::Refuse(code) = decide(zone_did, app_doc, app_doc_object_id, None) {
        if code == reason::NOT_IN_ZONE || code == reason::OWNER_MISMATCH {
            return refuse(publication, code, None);
        }
    }
    let _guard = PUBLICATION_LOCK.lock().await;
    let current = match current_app_did(client, &app_did).await {
        Ok(current) => current,
        Err(error) => return refuse(publication, reason::WRITE_FAILED, Some(error)),
    };
    match decide(zone_did, app_doc, app_doc_object_id, current.as_ref()) {
        Decision::Current => {
            publication.published = true;
            return publication;
        }
        Decision::Refuse(code) => {
            publication.current_version = current.map(|current| current.document_version);
            return refuse(publication, code, None);
        }
        Decision::Publish => {}
    }
    let Some(signer) = signer else {
        return refuse(publication, reason::SIGNER_UNAVAILABLE, None);
    };
    let actions = match registration(&app_did, zone_did, app_doc_value, version, signer, buckyos_kit::buckyos_get_unix_timestamp()) {
        Ok(actions) => actions,
        Err(error) => return refuse(publication, reason::WRITE_FAILED, Some(error)),
    };
    if let Err(error) = client.exec_tx(actions, None).await {
        return refuse(publication, reason::WRITE_FAILED, Some(error.to_string()));
    }
    publication.published = true;
    log::info!(
        "published App DID {} (app) at version {version}{}",
        app_did.to_string(),
        current
            .map(|current| format!(", replacing version {}", current.document_version))
            .unwrap_or_default()
    );
    publication
}

/// `publish_with` for this Control Panel: the Zone's system config, its DID and this OOD's key; afterwards the local
/// name-client forgets what it cached for the name.
pub(crate) async fn publish_app_did(app_doc: &AppDoc, app_doc_value: &Value, app_doc_object_id: &ObjId) -> AppDidPublication {
    let app_did = app_doc.app_did().clone();
    let failed = |detail: String| AppDidPublication {
        app_did: app_did.clone(),
        published: false,
        reason: Some(reason::WRITE_FAILED.to_string()),
        detail: Some(detail),
        document_version: Some(document_version(app_doc)),
        current_version: None,
    };
    let runtime = match buckyos_api::get_buckyos_api_runtime() {
        Ok(runtime) => runtime,
        Err(error) => return failed(error.to_string()),
    };
    let client = match runtime.get_system_config_client().await {
        Ok(client) => client,
        Err(error) => return failed(error.to_string()),
    };
    let signer = runtime.device_signer();
    let publication = publish_with(
        client.as_ref(),
        &runtime.zone_id,
        signer.as_ref(),
        app_doc,
        app_doc_value,
        app_doc_object_id,
    )
    .await;
    if publication.published {
        if let Some(names) = name_client::get_name_client() {
            let _ = names
                .invalidate_did_cache(&app_did, &name_lib::DidDocType::custom(APP_DOC_TYPE))
                .await;
        }
    } else if let Some(code) = publication.reason.as_deref() {
        log::warn!(
            "App DID {} not published: {code}{}",
            app_did.to_string(),
            publication.detail.as_deref().map(|detail| format!(" ({detail})")).unwrap_or_default()
        );
    }
    publication
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_system_config::TestSystemConfig;
    use buckyos_api::custody_cases::ALICE_OOD_KEY;
    use buckyos_api::{AppType, SubPkgDesc};
    use jsonwebtoken::{jwk::Jwk, DecodingKey, EncodingKey};

    const ALICE_OOD_X: &str = "T4Quc1L6Ogu4N2tTKOvneV1yYnBcmhP89B_RsuFsJZ8";

    fn zone() -> DID {
        DID::from_str("did:bns:alice").unwrap()
    }

    fn signer() -> DeviceSigner {
        DeviceSigner::new(
            DID::from_str("did:bns:ood1.alice").unwrap(),
            EncodingKey::from_ed_pem(ALICE_OOD_KEY.as_bytes()).unwrap(),
        )
    }

    /// An AppDoc as `pikg build` makes it: `exp` is build time plus five years.
    fn app_doc(app_did: &str, owner: &str, version: &str, built_at: u64) -> (AppDoc, Value, ObjId) {
        let owner = DID::from_str(owner).unwrap();
        let app_did = DID::from_str(app_did).unwrap();
        let app_id = buckyos_api::AppId::from_app_did(&app_did).unwrap();
        let doc = AppDoc::builder(AppType::Web, "notes", version, "alice", &owner)
            .app_did(app_did)
            .exp(built_at + DEFAULT_EXPIRE_TIME)
            .web_pkg(
                SubPkgDesc::new(format!("web.{app_id}#{version}"))
                    .package_meta_object_id(ObjId::new_by_raw("pkg".to_string(), vec![1u8; 32])),
            )
            .build()
            .unwrap();
        let mut value = serde_json::to_value(&doc).unwrap();
        value["last_update_time"] = json!(built_at);
        let doc: AppDoc = serde_json::from_value(value.clone()).unwrap();
        let id = build_named_object_by_json(OBJ_TYPE_APP_DOC, &value).0;
        (doc, value, id)
    }

    const DAY: u64 = 24 * 3600;
    const T0: u64 = 1_800_000_000;

    #[test]
    fn only_child_names_of_this_zone_owned_by_it_are_published() {
        let (doc, _, id) = app_doc("did:bns:notes.alice", "did:bns:alice", "0.1.0", T0);
        assert_eq!(decide(&zone(), &doc, &id, None), Decision::Publish);
        let (other_zone, _, id) = app_doc("did:bns:notes.bob", "did:bns:bob", "0.1.0", T0);
        assert_eq!(decide(&zone(), &other_zone, &id, None), Decision::Refuse(reason::NOT_IN_ZONE));
        let (grandchild, _, id) = app_doc("did:bns:notes.team.alice", "did:bns:alice", "0.1.0", T0);
        assert_eq!(decide(&zone(), &grandchild, &id, None), Decision::Refuse(reason::NOT_IN_ZONE));
        let (foreign_owner, _, id) = app_doc("did:bns:notes.alice", "did:bns:bob", "0.1.0", T0);
        assert_eq!(decide(&zone(), &foreign_owner, &id, None), Decision::Refuse(reason::OWNER_MISMATCH));
    }

    #[test]
    fn the_did_only_moves_to_a_later_standard_version() {
        let (doc, _, id) = app_doc("did:bns:notes.alice", "did:bns:alice", "0.2.0", T0);
        let current = |version: u64, id: &ObjId| CurrentAppDid { app_doc_object_id: id.clone(), document_version: version };
        let other = ObjId::new_by_raw(OBJ_TYPE_APP_DOC.to_string(), vec![7u8; 32]);
        assert_eq!(decide(&zone(), &doc, &id, Some(&current(T0, &id))), Decision::Current);
        assert_eq!(decide(&zone(), &doc, &id, Some(&current(T0 - DAY, &other))), Decision::Publish);
        assert_eq!(
            decide(&zone(), &doc, &id, Some(&current(T0 + DAY, &other))),
            Decision::Refuse(reason::OLDER_THAN_PUBLISHED)
        );
        assert_eq!(
            decide(&zone(), &doc, &id, Some(&current(T0, &other))),
            Decision::Refuse(reason::CONFLICTS_WITH_PUBLISHED)
        );
        // The Rust builder's one-year exp: the derived version lies four years back.
        let (mut short, mut value, _) = app_doc("did:bns:notes.alice", "did:bns:alice", "0.3.0", T0);
        short._base.exp = T0 + 365 * DAY;
        value["exp"] = json!(short._base.exp);
        let id = build_named_object_by_json(OBJ_TYPE_APP_DOC, &value).0;
        assert_eq!(decide(&zone(), &short, &id, None), Decision::Refuse(reason::EXP_NOT_STANDARD));
    }

    /// T0 ①②: the signed document carries the package's AppDoc unchanged (same object ID once decoded), its `kid`
    /// names the OOD (Zone custody), and the OOD key verifies it.
    #[test]
    fn the_registration_is_the_package_app_doc_signed_by_the_ood() {
        let (doc, value, id) = app_doc("did:bns:notes.alice", "did:bns:alice", "0.1.0", T0);
        let actions = registration(doc.app_did(), &zone(), &value, document_version(&doc), &signer(), 42).unwrap();
        let base = "resolver/cache/did:bns:notes.alice/app";
        let KVAction::Update(jwt) = &actions[&format!("{base}/doc")] else { panic!("doc is written") };
        let KVAction::Update(state) = &actions[&format!("{base}/state")] else { panic!("state is written") };
        assert_eq!(actions.len(), 2, "only the app slot");

        let header = jsonwebtoken::decode_header(jwt).unwrap();
        assert_eq!(header.kid.as_deref(), Some("did:bns:ood1.alice#main_key"));
        let key: Jwk = serde_json::from_value(json!({"kty": "OKP", "crv": "Ed25519", "x": ALICE_OOD_X})).unwrap();
        let claims = name_lib::decode_json_from_jwt_with_pk(jwt, &DecodingKey::from_jwk(&key).unwrap()).unwrap();
        assert_eq!(build_named_object_by_json(OBJ_TYPE_APP_DOC, &claims).0, id);
        assert_eq!(decode_registered_doc(jwt).unwrap(), CurrentAppDid { app_doc_object_id: id, document_version: T0 });

        let state: Value = serde_json::from_str(state).unwrap();
        assert_eq!(state["document_status"], "active");
        assert_eq!(state["document_version"], T0);
        assert_eq!(state["effective_owner"], "did:bns:alice");
    }

    #[tokio::test]
    async fn publishing_writes_once_and_keeps_the_latest_version() {
        let config = TestSystemConfig::start().await;
        let client = config.client();
        let signer = signer();
        let (v2, v2_value, v2_id) = app_doc("did:bns:notes.alice", "did:bns:alice", "0.2.0", T0);
        let published = publish_with(&client, &zone(), Some(&signer), &v2, &v2_value, &v2_id).await;
        assert!(published.published, "{published:?}");
        assert_eq!(published.document_version, Some(T0));
        let state_key = "resolver/cache/did:bns:notes.alice/app/state";
        let revision = config.kv.lock().unwrap().values[state_key].1;

        let again = publish_with(&client, &zone(), Some(&signer), &v2, &v2_value, &v2_id).await;
        assert!(again.published && again.reason.is_none());
        assert_eq!(config.kv.lock().unwrap().values[state_key].1, revision, "the same AppDoc is not rewritten");

        let (v1, v1_value, v1_id) = app_doc("did:bns:notes.alice", "did:bns:alice", "0.1.0", T0 - DAY);
        let older = publish_with(&client, &zone(), Some(&signer), &v1, &v1_value, &v1_id).await;
        assert!(!older.published);
        assert_eq!(older.reason.as_deref(), Some(reason::OLDER_THAN_PUBLISHED));
        assert_eq!(older.current_version, Some(T0));

        let (v3, v3_value, v3_id) = app_doc("did:bns:notes.alice", "did:bns:alice", "0.3.0", T0 + DAY);
        assert!(publish_with(&client, &zone(), None, &v3, &v3_value, &v3_id).await.reason.as_deref() == Some(reason::SIGNER_UNAVAILABLE));
        let newer = publish_with(&client, &zone(), Some(&signer), &v3, &v3_value, &v3_id).await;
        assert!(newer.published);
        let current = current_app_did(&client, v3.app_did()).await.unwrap().unwrap();
        assert_eq!(current.app_doc_object_id, v3_id);
        assert_eq!(current.document_version, T0 + DAY);

        let (foreign, foreign_value, foreign_id) = app_doc("did:bns:notes.bob", "did:bns:bob", "0.1.0", T0);
        let refused = publish_with(&client, &zone(), Some(&signer), &foreign, &foreign_value, &foreign_id).await;
        assert_eq!(refused.reason.as_deref(), Some(reason::NOT_IN_ZONE));
        assert!(!config.kv.lock().unwrap().values.keys().any(|key| key.contains("notes.bob")));
    }
}
