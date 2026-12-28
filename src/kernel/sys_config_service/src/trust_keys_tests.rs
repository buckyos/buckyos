use super::*;
use jsonwebtoken::EncodingKey;
use std::future::{poll_fn, Future};
use std::pin::{pin, Pin};
use std::task::Poll;

fn in_isolated_zone() -> bool {
    let thread = std::thread::current();
    let name = thread.name().unwrap();
    if std::env::var("BUCKYOS_TRUST_TEST").as_deref() == Ok(name) {
        return true;
    }

    let root = tempfile::tempdir().unwrap();
    let (_, public) = generate_ed25519_key_pair();
    let device = DeviceDocument::new_by_jwk("ood1", serde_json::from_value(public).unwrap());
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("BUCKYOS_TRUST_TEST", name)
        .env("BUCKYOS_ROOT", root.path())
        .env(
            "BUCKYOS_THIS_DEVICE",
            serde_json::to_string(&device).unwrap(),
        )
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

fn zone_config() -> (String, EncodingKey) {
    let (_, owner) = generate_ed25519_key_pair();
    let zone = ZoneDocument::new(
        DID::new("web", "home.example.com"),
        DID::new("bns", "alice"),
        serde_json::from_value(owner).unwrap(),
    );
    let (private, public) = generate_ed25519_key_pair();
    let hub = VerifyHubInfo {
        public_key: serde_json::from_value(public).unwrap(),
    };
    let cfg = ZoneConfig::from_zone_document(&zone, Some(hub)).unwrap();
    (
        serde_json::to_string(&cfg).unwrap(),
        EncodingKey::from_ed_pem(private.as_bytes()).unwrap(),
    )
}

fn signed_session(key: &EncodingKey, subject: &str, exp: u64) -> String {
    let mut token = test_session_token(Some(subject), None);
    token.exp = Some(exp);
    bind_token_principal_kind(&mut token, TokenPrincipalKind::System);
    bind_token_target(
        &mut token,
        &AuthTarget::system(SystemServiceId::parse("verify-hub").unwrap()),
        TokenUse::Session,
    )
    .unwrap();
    token
        .generate_jwt(Some(VERIFY_HUB_TOKEN_ISSUER.to_string()), key)
        .unwrap()
}

async fn rpc(method: &str, params: Value, jwt: &str) -> Result<Value> {
    SystemConfigServer::new()
        .process_request(method.into(), params, Some(jwt.into()))
        .await
}

async fn read_settings(jwt: &str) -> Result<Value> {
    rpc("sys_config_get", json!({"key":"users/alice/settings"}), jwt).await
}

async fn start_zone() -> (String, EncodingKey) {
    let (cfg, key) = zone_config();
    {
        let store = SYS_STORE.lock().await;
        store.create("boot/config", &cfg).await.unwrap();
        store
            .create("system/rbac/policy", "g, ood1, ood")
            .await
            .unwrap();
        store
            .create("users/alice/settings", r#"{"type":"admin"}"#)
            .await
            .unwrap();
    }
    handle_refresh_trust_keys(TrustReload::Startup)
        .await
        .unwrap();
    (cfg, key)
}

async fn expect_pending(mut future: Pin<&mut impl Future>) {
    poll_fn(|cx| Poll::Ready(assert!(future.as_mut().poll(cx).is_pending()))).await;
}

#[tokio::test]
async fn verify_hub_read_during_reload_keeps_the_complete_snapshot() {
    if !in_isolated_zone() {
        return;
    }
    let (_, key) = start_zone().await;
    let jwt = signed_session(&key, "ood1", buckyos_get_unix_timestamp() + 600);
    let before = read_settings(&jwt).await.unwrap();
    assert_eq!(before["value"], r#"{"type":"admin"}"#);
    let store = SYS_STORE.lock().await;
    let mut reload = pin!(handle_refresh_trust_keys(TrustReload::ConfigWrite));
    expect_pending(reload.as_mut()).await;
    let keys = TRUST_KEYS.lock().await;
    for id in [
        "verify-hub",
        "did:bns:alice",
        "root",
        "$default",
        "ood1",
        &current_bootstrap_device().unwrap().id.to_string(),
    ] {
        assert!(keys.contains_key(id), "missing {id}");
    }
    drop(keys);
    let mut request = pin!(read_settings(&jwt));
    expect_pending(request.as_mut()).await;
    drop(store);
    reload.await.unwrap();
    assert_eq!(request.await.unwrap(), before);
    assert_eq!(read_settings(&jwt).await.unwrap(), before);
}

#[tokio::test]
async fn failed_reload_preserves_keys_and_rejects_incomplete_boot_writes() {
    if !in_isolated_zone() {
        return;
    }
    let (cfg, key) = start_zone().await;
    let jwt = signed_session(&key, "ood1", buckyos_get_unix_timestamp() + 600);
    let mut truncated: Value = serde_json::from_str(&cfg).unwrap();
    let mut incomplete = truncated.clone();
    truncated["verify_hub_info"]["public_key"]["x"] = json!("AA");
    incomplete
        .as_object_mut()
        .unwrap()
        .remove("verify_hub_info");
    for invalid in [
        "{".to_string(),
        incomplete.to_string(),
        truncated.to_string(),
    ] {
        assert!(rpc(
            "sys_config_set",
            json!({"key":"boot/config","value":invalid}),
            &jwt
        )
        .await
        .is_err());
        {
            let store = SYS_STORE.lock().await;
            assert_eq!(
                store.get("boot/config".into()).await.unwrap().as_ref(),
                Some(&cfg)
            );
            store.set("boot/config".into(), invalid).await.unwrap();
        }
        assert!(rpc("sys_refresh_trust_keys", json!({}), &jwt)
            .await
            .is_err());
        assert_eq!(TRUST_KEYS.lock().await.len(), 6);
        read_settings(&jwt).await.unwrap();
        SYS_STORE
            .lock()
            .await
            .set("boot/config".into(), cfg.clone())
            .await
            .unwrap();
    }
    assert!(rpc("sys_config_delete", json!({"key":"boot/config"}), &jwt)
        .await
        .is_err());
    rpc("sys_refresh_trust_keys", json!({}), &jwt)
        .await
        .unwrap();
}

#[tokio::test]
async fn security_transactions_serialize_rotation_and_revocation_with_reads() {
    if !in_isolated_zone() {
        return;
    }
    let (_, key) = start_zone().await;
    let now = buckyos_get_unix_timestamp();
    let old = signed_session(&key, "ood1", now + 600);
    let (next_cfg, next_key) = zone_config();
    let next = signed_session(&next_key, "ood1", now + 600);
    assert!(matches!(
        read_settings(&next).await,
        Err(RPCErrors::InvalidToken(_))
    ));
    assert!(matches!(
        read_settings(&signed_session(&key, "ood1", now - 600)).await,
        Err(RPCErrors::InvalidToken(_))
    ));
    let store = SYS_STORE.lock().await;
    let mut rotate = pin!(rpc(
        "sys_config_exec_tx",
        json!({"actions":{
            "obj://config/boot/config":{"action":"update","value":next_cfg},
            "system/rbac/policy":{"action":"update","value":"g, ood2, ood"}
        }}),
        &old
    ));
    expect_pending(rotate.as_mut()).await;
    let mut old_read = pin!(read_settings(&old));
    let mut new_read = pin!(read_settings(&next));
    let allowed = signed_session(&next_key, "ood2", now + 600);
    let mut refresh = pin!(rpc("sys_refresh_trust_keys", json!({}), &allowed));
    expect_pending(old_read.as_mut()).await;
    expect_pending(new_read.as_mut()).await;
    expect_pending(refresh.as_mut()).await;
    drop(store);
    rotate.await.unwrap();
    let (stale, revoked, refreshed) = tokio::join!(old_read, new_read, refresh);
    assert!(matches!(stale, Err(RPCErrors::InvalidToken(_))));
    assert!(matches!(revoked, Err(RPCErrors::NoPermission(_))));
    refreshed.unwrap();
    read_settings(&allowed).await.unwrap();
    rpc(
        "sys_config_append",
        json!({"key":"system/rbac/policy", "append_value":"\ng, ood1, ood"}),
        &allowed,
    )
    .await
    .unwrap();
    read_settings(&next).await.unwrap();
    assert!(read_settings(&old).await.is_err());
}

#[tokio::test]
async fn first_boot_can_load_policy_before_verify_hub_is_configured() {
    if !in_isolated_zone() {
        return;
    }
    handle_refresh_trust_keys(TrustReload::Startup)
        .await
        .unwrap();
    assert!(BOOTSTRAP_CONFIG_MODE.load(Ordering::Acquire));
    assert_eq!(TRUST_KEYS.lock().await.len(), 2);
    let (cfg, key) = zone_config();
    let jwt = signed_session(&key, "ood1", buckyos_get_unix_timestamp() + 600);
    assert!(matches!(
        read_settings(&jwt).await,
        Err(RPCErrors::InvalidToken(_))
    ));
    SYS_STORE
        .lock()
        .await
        .create("system/rbac/policy", "g, ood1, ood")
        .await
        .unwrap();
    handle_refresh_trust_keys(TrustReload::ConfigWrite)
        .await
        .unwrap();
    assert!(handle_refresh_trust_keys(TrustReload::Explicit)
        .await
        .is_err());
    SYS_STORE
        .lock()
        .await
        .create("boot/config", &cfg)
        .await
        .unwrap();
    handle_refresh_trust_keys(TrustReload::ConfigWrite)
        .await
        .unwrap();
    rpc("sys_refresh_trust_keys", json!({}), &jwt)
        .await
        .unwrap();
    assert!(!BOOTSTRAP_CONFIG_MODE.load(Ordering::Acquire));
}

#[tokio::test]
async fn committed_revocation_cannot_fall_back_to_old_policy_after_reload_error() {
    if !in_isolated_zone() {
        return;
    }
    let (cfg, key) = start_zone().await;
    let jwt = signed_session(&key, "ood1", buckyos_get_unix_timestamp() + 600);
    let policy = |value: &str| json!({"key": RBAC_POLICY_KEY, "value":value});
    assert!(rpc("sys_config_set", policy("g, incomplete"), &jwt)
        .await
        .is_err());
    let store = SYS_STORE.lock().await;
    assert_eq!(
        store.get(RBAC_POLICY_KEY.into()).await.unwrap().as_deref(),
        Some("g, ood1, ood")
    );
    store.set("boot/config".into(), "{".into()).await.unwrap();
    drop(store);

    assert!(rpc("sys_config_set", policy("g, ood2, ood"), &jwt)
        .await
        .is_err());
    assert_eq!(
        *SECURITY_RELOAD_PENDING.read().await,
        Some(TrustReload::ConfigWrite)
    );
    assert!(read_settings(&jwt).await.is_err());
    SYS_STORE
        .lock()
        .await
        .set("boot/config".into(), cfg)
        .await
        .unwrap();
    assert!(matches!(
        read_settings(&jwt).await,
        Err(RPCErrors::NoPermission(_))
    ));
    assert_eq!(*SECURITY_RELOAD_PENDING.read().await, None);
}
