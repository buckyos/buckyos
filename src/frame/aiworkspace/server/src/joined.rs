use crate::{auth::AuthError, blocking, directory, AppState};
use aiworkspace_core::{id::is_workspace_id, WsError, WsResult};
use aiworkspace_store::{Caller, CallerClass};
use buckyos_api::{
    federation_consents_key, get_buckyos_api_runtime, same_zone, token_auth_method,
    token_is_external, validate_verify_hub_token_claims, AccessDenial, AuthMethod, CrossZoneClient,
    DenyReason, FederationConsents, Principal, SessionScope, SystemConfigError, TokenPrincipalKind,
    TokenUse, AIWORKSPACE_SERVICE_NAME,
};
use futures_util::{stream, StreamExt};
use name_lib::DID;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

pub async fn authenticate(state: &AppState, token: &str) -> Result<Caller, AuthError> {
    let denied = || AuthError::Denied(AccessDenial::new(DenyReason::SessionKindNotAllowed));
    let runtime = get_buckyos_api_runtime().map_err(|_| denied())?;
    let verified = runtime
        .verify_session_token_opened(token, SessionScope::AiWorkspaceList)
        .await
        .map_err(|_| denied())?;
    let claims =
        validate_verify_hub_token_claims(&verified, TokenUse::Session).map_err(|_| denied())?;
    if claims.principal_kind != TokenPrincipalKind::User
        || claims.target.canonical_key() != "system:aiworkspace"
        || !token_is_external(&verified)
        || token_auth_method(&verified) != Some(AuthMethod::CrossZoneAssertion)
    {
        return Err(denied());
    }
    if !state
        .auth
        .sso_settings()
        .await
        .map_err(AuthError::Denied)?
        .did_login_enabled
    {
        return Err(AuthError::Denied(AccessDenial::new(
            DenyReason::ZoneMethodDisabled,
        )));
    }
    let did = verified
        .sub
        .as_deref()
        .filter(|s| s.starts_with("did:"))
        .ok_or_else(denied)?;
    Ok(Caller::external(did))
}

fn zones(consents: FederationConsents, home: &DID) -> Vec<DID> {
    consents
        .into_keys()
        .filter_map(|key| DID::from_str(key.strip_suffix("|system:aiworkspace")?).ok())
        .filter(|zone| !same_zone(zone, home))
        .collect()
}

fn inline_image(url: &str) -> bool {
    url.len() <= 700_000
        && [
            "data:image/png;base64,",
            "data:image/jpeg;base64,",
            "data:image/webp;base64,",
        ]
        .iter()
        .any(|prefix| url.starts_with(prefix))
}

async fn avatars(rows: &[Value]) -> BTreeMap<String, String> {
    let owners: BTreeSet<_> = rows
        .iter()
        .filter(|item| item["owner"] != true)
        .filter_map(|item| item["owner_principal"].as_str())
        .filter(|id| {
            !id.is_empty()
                && !matches!(*id, "." | "..")
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
        })
        .collect();
    if owners.is_empty() {
        return BTreeMap::new();
    }
    let Ok(runtime) = get_buckyos_api_runtime() else {
        return BTreeMap::new();
    };
    let Ok(config) = runtime.get_system_config_client().await else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for owner in owners {
        let Ok(record) = config.get(&format!("users/{owner}/profile")).await else {
            continue;
        };
        let Ok(profile) = serde_json::from_str::<buckyos_api::UserPrivateProfile>(&record.value)
        else {
            continue;
        };
        if let Some(url) = profile
            .to_public_profile()
            .avatar
            .filter(|url| inline_image(url))
        {
            out.insert(owner.to_owned(), url);
        }
    }
    out
}

async fn previews(state: &AppState, rows: &mut [Value], covers: Vec<(usize, String)>) {
    if covers.is_empty() {
        return;
    }
    let Ok(nfs) = directory::Nfs::open(state).await else {
        return;
    };
    let nfs = &nfs;
    let mut stills = stream::iter(covers)
        .map(|(index, object)| async move { (index, directory::cover_still(nfs, &object).await) })
        .buffer_unordered(4);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while let Ok(Some((index, image))) = tokio::time::timeout_at(deadline, stills.next()).await {
        rows[index]["cover_preview"] = json!(image);
    }
}

pub async fn home_cards(state: &Arc<AppState>, caller: &Caller, remote: bool) -> WsResult<Value> {
    let (st, c) = (state.clone(), caller.clone());
    let (mut response, covers) = blocking(move || {
        let mut result = st.svc.list_workspaces(&c)?;
        let mut covers = Vec::new();
        if remote {
            for (index, row) in result["workspaces"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .enumerate()
            {
                let cover = row["cover"].take();
                let Some(object) = cover["object_id"].as_str() else {
                    continue;
                };
                let Some(id) = row["workspace_id"].as_str() else {
                    continue;
                };
                if st
                    .with_ws(id, |ws| ws.can_read_asset(&c, object))
                    .unwrap_or(false)
                {
                    covers.push((index, object.to_owned()));
                }
            }
        }
        Ok((result, covers))
    })
    .await?;
    if let Some(rows) = response["workspaces"].as_array_mut() {
        let faces = avatars(rows).await;
        previews(state, rows, covers).await;
        response["avatars"] = json!(faces);
    }
    Ok(response)
}

#[derive(Deserialize, Serialize)]
struct Card {
    #[serde(skip_deserializing)]
    zone_host: String,
    workspace_id: String,
    title: String,
    epoch: String,
    head_seq: u64,
    capabilities: Vec<String>,
    owner_principal: Option<String>,
    #[serde(skip_deserializing)]
    owner_avatar: Option<String>,
    cover_preview: Option<String>,
    updated_at: Option<String>,
    opened_at: Option<String>,
    public: Option<bool>,
    tags: Option<Vec<String>>,
    live_sessions: Option<usize>,
}

fn cards(host: &str, response: Value) -> Option<Vec<Card>> {
    if response["ok"] != true {
        return None;
    }
    let mut out = Vec::new();
    for item in response["workspaces"].as_array()? {
        let Ok(mut card) = serde_json::from_value::<Card>(item.clone()) else {
            continue;
        };
        if !is_workspace_id(&card.workspace_id) {
            continue;
        }
        card.zone_host = host.to_owned();
        card.owner_avatar = card
            .owner_principal
            .as_ref()
            .and_then(|owner| response["avatars"][owner].as_str())
            .filter(|url| inline_image(url))
            .map(str::to_owned);
        card.cover_preview = card.cover_preview.filter(|url| inline_image(url));
        out.push(card);
    }
    Some(out)
}

async fn fetch(client: &CrossZoneClient, person: &Principal, zone: DID) -> Option<Vec<Card>> {
    let host = client.zone_host(&zone).await.ok()?;
    let response = client
        .call(
            &zone,
            AIWORKSPACE_SERVICE_NAME,
            person,
            "ws.list",
            json!({"memberships_only":true}),
        )
        .await
        .ok()?;
    cards(&host, response)
}

fn unavailable() -> WsError {
    WsError::io("workspace memberships unavailable")
}

pub async fn list(state: &AppState, caller: &Caller) -> WsResult<Value> {
    let empty = json!({"ok": true, "joined": [], "unavailable_zones": 0});
    if !matches!(caller.class, CallerClass::Account { .. }) {
        return Ok(empty);
    }
    let Ok(runtime) = get_buckyos_api_runtime() else {
        return Ok(empty);
    };
    let config = runtime
        .get_system_config_client()
        .await
        .map_err(|_| unavailable())?;
    let key = federation_consents_key(&caller.principal);
    config.invalidate_cache(&key).await;
    let consents = match config.get(&key).await {
        Ok(data) => serde_json::from_str(&data.value).map_err(|_| unavailable())?,
        Err(SystemConfigError::KeyNotFound(_)) => return Ok(empty),
        Err(_) => return Err(unavailable()),
    };
    let targets = zones(consents, &runtime.zone_id);
    if targets.is_empty() {
        return Ok(empty);
    }
    let mut account = caller.clone();
    state
        .auth
        .load_did(&mut account)
        .await
        .map_err(|_| unavailable())?;
    let principal = Principal::new(
        DID::from_str(account.did().ok_or_else(unavailable)?).map_err(|_| unavailable())?,
    );
    let client = state
        .cross_zone
        .get_or_try_init(|| async {
            CrossZoneClient::from_runtime(runtime).map_err(|_| unavailable())
        })
        .await?;
    Ok(collect(client, &principal, targets).await)
}

async fn collect(client: &CrossZoneClient, principal: &Principal, targets: Vec<DID>) -> Value {
    let mut pending = stream::iter(targets)
        .map(|zone| tokio::time::timeout(Duration::from_secs(8), fetch(client, principal, zone)))
        .buffer_unordered(4);
    let mut joined = BTreeMap::new();
    let mut failed = 0;
    while let Some(result) = pending.next().await {
        if let Ok(Some(rows)) = result {
            for row in rows {
                joined.insert((row.zone_host.clone(), row.workspace_id.clone()), row);
            }
        } else {
            failed += 1;
        }
    }
    json!({"ok":true,"joined":joined.into_values().collect::<Vec<_>>(),"unavailable_zones":failed})
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::post, Json, Router};
    use buckyos_api::{
        custody_cases, verify_signed_assertion, BuckyOSRuntime, BuckyOSRuntimeType, CROSS_ZONE_LOGIN_METHOD,
    };
    use name_lib::DidDocType;
    use std::sync::Arc;

    #[tokio::test]
    async fn only_consented_workspace_zones_and_the_signed_in_did() {
        let home = DID::from_str("did:web:alice.example").unwrap();
        let target = DID::from_str(custody_cases::TARGET_ZONE).unwrap();
        let consents = serde_json::from_value(json!({
            "did:web:target.example|system:aiworkspace": {"granted_at":1,"profile_scope":1},
            "did:web:down.example|system:aiworkspace": {"granted_at":2,"profile_scope":1},
            "did:web:alice.example|system:aiworkspace": {"granted_at":3,"profile_scope":1},
            "did:web:unrelated.example|system:homestation": {"granted_at":4,"profile_scope":1}
        }))
        .unwrap();
        let targets = zones(consents, &home);
        assert_eq!(targets.len(), 2);
        let resolver = custody_cases::resolver().with_doc(
            &target,
            Some(DidDocType::Zone),
            json!({"id":custody_cases::TARGET_ZONE, "owner":custody_cases::TARGET_ZONE,
            "hostname":"work.example","oods":[],"boot_jwt":"","exp":4102444800u64,"iat":1,
            "verificationMethod":[],"authentication":[]}),
        );
        let user = Principal::new(DID::from_str("did:bns:lucy").unwrap());
        let routes = Router::new().route("/kapi/verify-hub", post(|Json(req): Json<Value>| async move {
            assert_eq!(req["method"], CROSS_ZONE_LOGIN_METHOD);
            let custody = custody_cases::resolver().with_doc(
                &DID::from_str("did:bns:lucy").unwrap(), None,
                json!({"@context":"https://www.buckyos.org/ns/owner", "id":"did:bns:lucy", "binded_zone_list":["did:web:alice.example"]}),
            );
            let identity = verify_signed_assertion(&custody, req["params"]["assertion"].as_str().unwrap(),
                &DID::from_str(custody_cases::TARGET_ZONE).unwrap(), "work.example", buckyos_kit::buckyos_get_unix_timestamp()).await.unwrap();
            assert_eq!(identity.requester.to_string(), "did:bns:lucy");
            assert_eq!(identity.target.canonical_key(), "system:aiworkspace");
            Json(json!({"sys":req["sys"],"result":{"session_token":"remote-list","refresh_token":"refresh"}}))
        })).route("/kapi/aiworkspace",post(|Json(req): Json<Value>| async move {
            assert_eq!(req["method"], "ws.list");
            assert_eq!(req["params"], json!({"memberships_only":true}));
            assert_eq!(req["sys"][1], "remote-list");
            let row = json!({"workspace_id":"ws_2612abcd", "title":"Shared", "epoch":"e", "head_seq":1,
                "capabilities":["read"], "zone_host":"wrong.example", "owner":true, "cover":{"object_id":"another"},
                "owner_principal":"alice", "cover_preview":"data:image/jpeg;base64,AA==", "owner_avatar":"https://wrong.example/a"});
            let avatars = json!({"alice":"data:image/png;base64,AA=="});
            Json(json!({"sys":[req["sys"][0]],"result":{"ok":true,"avatars":avatars,"workspaces":[row,row,{"workspace_id":"invalid"}]}}))
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let serve = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let key = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(key.path(), custody_cases::ALICE_OOD_KEY).unwrap();
        let mut runtime = BuckyOSRuntime::new(AIWORKSPACE_SERVICE_NAME, None, BuckyOSRuntimeType::KernelService);
        runtime.zone_id = home;
        let mut device = name_lib::DeviceDocument::new("ood1", "test-key".into());
        device.id = DID::from_str("did:web:ood1.alice.example").unwrap();
        runtime.device_config = Some(device);
        assert!(CrossZoneClient::from_runtime(&runtime).is_err());
        runtime.device_private_key = Some(name_lib::load_private_key(key.path()).unwrap());
        let client = CrossZoneClient::from_runtime(&runtime)
            .unwrap()
            .with_resolver(Arc::new(resolver))
            .with_local_zone("work.example", origin);
        let response = collect(&client, &user, targets).await;
        serve.abort();
        assert_eq!(response["unavailable_zones"], 1);
        assert_eq!(response["joined"].as_array().unwrap().len(), 1);
        let card = &response["joined"][0];
        assert_eq!(card["zone_host"], "work.example");
        assert_eq!(card["workspace_id"], "ws_2612abcd");
        assert_eq!(card["owner_avatar"], "data:image/png;base64,AA==");
        assert_eq!(card["cover_preview"], "data:image/jpeg;base64,AA==");
        assert!(!inline_image("https://wrong.example/image.png"));
        assert!(!inline_image("data:image/svg+xml;base64,AA=="));
        assert!(card.get("owner").is_none() && card.get("cover").is_none());
    }
}
