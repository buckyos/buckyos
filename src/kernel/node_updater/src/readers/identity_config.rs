use super::{files, Context, Failure};
use buckyos_api::{
    build_current_rbac_config, decode_contact_projection_config,
    decode_device_config_without_verify, decode_user_group, did_binding_key, oauth_subject_key,
    resource_share_acceptance_key, resource_share_pending_key, user_did_from_doc_value,
    valid_resource_share_id, valid_user_invite_id, AppIdentityBinding, AppInstanceId,
    AppLoginSettings, AuthTarget, DidBindingRecord, ExclusiveInvite, FederationConsents,
    OAuthSubject, ResourceShare, ResourceShareAcceptance, ResourceShareRecipientEmail,
    ResourceShareRequestIndex, RetiredOAuthSource, SsoSettings, UserInviteRecord, UserSettings,
    UserType,
};
use jsonwebtoken::EncodingKey;
use name_lib::{DeviceInfo, UserPrivateProfile, DID};

pub(super) fn identity(ctx: &mut Context) -> Result<(), Failure> {
    for (raw_key, bytes) in &ctx.snapshot {
        let Ok(key) = std::str::from_utf8(raw_key) else {
            continue;
        };
        let parts: Vec<_> = key.split('/').collect();
        let text = || std::str::from_utf8(bytes).map_err(|e| ctx.unsupported(key, e));
        match parts.as_slice() {
            ["system", "rbac", "policy"] => {
                let tail = text()?;
                for (i, line) in tail.lines().map(str::trim).enumerate() {
                    if line.is_empty() || line.starts_with('#') {
                        continue;
                    }
                    let fields: Vec<_> = line.split(',').map(str::trim).collect();
                    if !matches!(
                        fields.as_slice(),
                        ["p", _, _, _, "allow" | "deny"] | ["g", _, _]
                    ) {
                        return Err(ctx
                            .unsupported(key, format!("unknown policy layout at line {}", i + 1)));
                    }
                }
                let rule = build_current_rbac_config(Some(tail));
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| ctx.error(key, e))?
                    .block_on(rbac::create_enforcer(&rule.model, &rule.policy))
                    .map_err(|_| ctx.unsupported(key, "cannot load stored RBAC policy"))?;
            }
            ["users", _, "doc"] => {
                user_did_from_doc_value(key, text()?).map_err(|e| ctx.unsupported(key, e))?;
            }
            ["users", owner, "settings"] => {
                let settings: UserSettings = serde_json::from_slice(bytes)
                    .map_err(|_| ctx.unsupported(key, "unrecognized user settings"))?;
                // Scheduler stores the zone root account at users/root/settings
                // under the owner's user ID (SystemConfigBuilder::add_default_accounts).
                if *owner == "root" {
                    if !matches!(settings.user_type, UserType::Root) {
                        return Err(ctx.unsupported(key, "root settings must have type root"));
                    }
                } else if settings.user_id != *owner {
                    return Err(ctx.unsupported(key, "user ID differs from the config path"));
                }
            }
            ["users", _, "profile"] => {
                serde_json::from_slice::<UserPrivateProfile>(bytes)
                    .map_err(|_| ctx.unsupported(key, "unrecognized private profile"))?;
            }
            ["devices", name, "doc"] => {
                let doc = decode_device_config_without_verify(text()?)
                    .map_err(|_| ctx.unsupported(key, "unrecognized signed device document"))?;
                if doc.name != *name {
                    return Err(ctx.unsupported(key, "device name differs from the config path"));
                }
            }
            ["devices", name, "info"] => {
                let info: DeviceInfo = serde_json::from_slice(bytes)
                    .map_err(|_| ctx.unsupported(key, "unrecognized device info"))?;
                if info.device_doc.name != *name {
                    return Err(ctx.unsupported(key, "device name differs from the config path"));
                }
            }
            ["system", "user_groups", "_projections"] => {
                decode_contact_projection_config(text()?).map_err(|e| ctx.unsupported(key, e))?;
            }
            ["system", "user_groups", id] => {
                decode_user_group(id, text()?).map_err(|e| ctx.unsupported(key, e))?;
            }
            ["security", _, "key"] => {
                EncodingKey::from_ed_pem(bytes)
                    .map_err(|_| ctx.unsupported(key, "not an Ed25519 PKCS#8 private key"))?;
            }
            _ => continue,
        }
    }
    Ok(())
}

pub(super) fn sso(ctx: &mut Context) -> Result<(), Failure> {
    for (raw_key, bytes) in &ctx.snapshot {
        let Ok(key) = std::str::from_utf8(raw_key) else {
            continue;
        };
        let parts: Vec<_> = key.split('/').collect();
        let account = |name: &str| {
            if files::component(name) {
                Ok(())
            } else {
                Err(ctx.unsupported(key, "unrecognized account binding"))
            }
        };
        match parts.as_slice() {
            ["system", "sso", "settings"] => {
                serde_json::from_slice::<SsoSettings>(bytes)
                    .map_err(|_| ctx.unsupported(key, "unrecognized SSO settings"))?;
            }
            ["services", "control_panel", "oauth", "retired_sources"] => {
                serde_json::from_slice::<Vec<RetiredOAuthSource>>(bytes)
                    .map_err(|_| ctx.unsupported(key, "unrecognized retired login sources"))?;
            }
            ["services", "control_panel", "oauth", "subjects", id] => {
                let subject: OAuthSubject = serde_json::from_slice(bytes)
                    .map_err(|_| ctx.unsupported(key, "unrecognized OAuth subject"))?;
                if oauth_subject_key(&subject.identity.issuer, &subject.identity.sub) != *id {
                    return Err(ctx.unsupported(key, "OAuth subject differs from the config path"));
                }
            }
            ["services", "control_panel", "oauth", "labels", _] => {
                let hash = |c: &u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
                if bytes.len() != 64 || !bytes.iter().all(hash) {
                    return Err(ctx.unsupported(key, "unrecognized OAuth identity index"));
                }
            }
            ["services", "control_panel", "oauth", "bindings", _] => {
                account(std::str::from_utf8(bytes).unwrap_or_default())?;
            }
            ["services", "control_panel", "native_login_bindings", _] => {
                account(&serde_json::from_slice::<String>(bytes).unwrap_or_default())?;
            }
            ["services", "control_panel", "user_login_sources", _, _] => {
                if !bytes.starts_with(b"\"did:") || serde_json::from_slice::<DID>(bytes).is_err() {
                    return Err(ctx.unsupported(key, "unrecognized login source"));
                }
            }
            ["services", "control_panel", "user_invites", id] => {
                let refuse = || ctx.unsupported(key, "unrecognized user invitation");
                let invite: UserInviteRecord = serde_json::from_slice(bytes).map_err(|_| refuse())?;
                if !valid_user_invite_id(id)
                    || invite.invite_id != *id
                    || !matches!(invite.state.as_str(), "pending" | "accepted")
                {
                    return Err(refuse());
                }
            }
            ["services", "control_panel", "user_invite_receipts", id] => {
                if !valid_user_invite_id(id) {
                    return Err(ctx.unsupported(key, "unrecognized invitation receipt"));
                }
                account(&serde_json::from_slice::<String>(bytes).unwrap_or_default())?;
            }
            ["services", "control_panel", "system_invite_issuers"] => {
                let issuers = serde_json::from_slice::<Vec<String>>(bytes);
                if issuers.map_or(true, |issuers| issuers.iter().any(String::is_empty)) {
                    return Err(ctx.unsupported(key, "unrecognized invitation issuers"));
                }
            }
            ["services", "control_panel", "did_bindings", _] => {
                let refuse = || ctx.unsupported(key, "unrecognized DID binding");
                let binding: DidBindingRecord = serde_json::from_slice(bytes).map_err(|_| refuse())?;
                if did_binding_key(&binding.did) != key || DID::from_str(&binding.did).is_err() {
                    return Err(refuse());
                }
                account(&binding.user_id)?;
            }
            ["users", _, "federation_app_consents"] => {
                let refuse = || ctx.unsupported(key, "unrecognized federation consents");
                let consents: FederationConsents =
                    serde_json::from_slice(bytes).map_err(|_| refuse())?;
                let valid = |id: &String| {
                    id.split_once('|').is_some_and(|(zone, app)| {
                        DID::from_str(zone).is_ok() && AuthTarget::from_canonical_key(app).is_ok()
                    })
                };
                if !consents.keys().all(valid) {
                    return Err(refuse());
                }
            }
            ["services", "control_panel", "resource_shares", id] => {
                let refuse = || ctx.unsupported(key, "unrecognized resource share");
                let share: ResourceShare = serde_json::from_slice(bytes).map_err(|_| refuse())?;
                if !valid_resource_share_id(id) || share.invite_id != *id {
                    return Err(refuse());
                }
            }
            [
                "services",
                "control_panel",
                kind @ ("resource_share_acceptances" | "resource_share_pending"),
                _,
                _,
            ] => {
                let refuse = || ctx.unsupported(key, "unrecognized resource share acceptance");
                let accepted: ResourceShareAcceptance =
                    serde_json::from_slice(bytes).map_err(|_| refuse())?;
                let expected = if *kind == "resource_share_pending" {
                    resource_share_pending_key(&accepted.invite_id, &accepted.did)
                } else {
                    resource_share_acceptance_key(&accepted.invite_id, &accepted.did)
                };
                if expected != key {
                    return Err(refuse());
                }
            }
            ["services", "control_panel", "resource_share_callbacks", id] => {
                let secret = serde_json::from_slice::<String>(bytes).unwrap_or_default();
                if !valid_resource_share_id(id) || secret.is_empty() {
                    return Err(ctx.unsupported(key, "unrecognized resource share callback"));
                }
            }
            ["services", "control_panel", "resource_share_requests", _] => {
                let refuse = || ctx.unsupported(key, "unrecognized resource share request");
                let index: ResourceShareRequestIndex =
                    serde_json::from_slice(bytes).map_err(|_| refuse())?;
                if !valid_resource_share_id(&index.invite_id) || index.digest.is_empty() {
                    return Err(refuse());
                }
            }
            ["services", "control_panel", "resource_share_recipients", id] => {
                if !valid_resource_share_id(id)
                    || serde_json::from_slice::<ResourceShareRecipientEmail>(bytes).is_err()
                {
                    return Err(ctx.unsupported(key, "unrecognized resource share recipient"));
                }
            }
            ["services", "control_panel", "exclusive_invites", id] => {
                let refuse = || ctx.unsupported(key, "unrecognized exclusive invitation");
                let invite: ExclusiveInvite = serde_json::from_slice(bytes).map_err(|_| refuse())?;
                if invite.invite_id != *id {
                    return Err(refuse());
                }
                account(&invite.user_id)?;
            }
            ["services", "control_panel", "app_login", id] => {
                if id.parse::<AppInstanceId>().is_err()
                    || serde_json::from_slice::<AppLoginSettings>(bytes).is_err()
                {
                    return Err(ctx.unsupported(key, "unrecognized App login switch"));
                }
            }
            ["services", "control_panel", "app_identities", id, _] => {
                let refuse = || ctx.unsupported(key, "unrecognized App identity binding");
                let binding: AppIdentityBinding =
                    serde_json::from_slice(bytes).map_err(|_| refuse())?;
                if id.parse::<AppInstanceId>().is_err() {
                    return Err(refuse());
                }
                account(&binding.user_id)?;
            }
            _ => continue,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn verifying_identity_records_preserves_authorization_text_and_revisions() {
        let root = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let path = root.path().join("local/system_config");
        let policy = b"# local grant\r\ng, demo, users\r\n";
        {
            let db = crate::readers::ver0_system_config(&path);
            db.insert(b"system/rbac/policy", policy.as_slice()).unwrap();
            db.insert(b"users/demo/doc", br#"{"id":"did:bns:demo"}"#.as_slice())
                .unwrap();
            db.flush().unwrap();
        }
        let run = super::super::prepare(
            root.path(),
            &root.path().join("security"),
            work.path(),
        )
        .unwrap();
        assert!(run.changes.is_empty());
        let db = sled::open(path).unwrap();
        assert_eq!(
            db.get("system/rbac/policy").unwrap().unwrap().as_ref(),
            policy
        );
        assert!(db.scan_prefix("__meta/revision/").next().is_none());
    }

    #[test]
    fn root_settings_carry_the_owner_id_and_other_accounts_match_their_path() {
        let settings = |user_id: &str, user_type: &str| {
            serde_json::json!({
                "user_id": user_id, "type": user_type, "password": "hash",
                "state": "active", "res_pool_id": "default", "is_local": true,
            })
            .to_string()
        };
        for (key, value, accepted) in [
            // As written by SystemConfigBuilder::add_default_accounts.
            ("users/root/settings", settings("alice", "root"), true),
            ("users/alice/settings", settings("alice", "admin"), true),
            ("users/root/settings", settings("alice", "admin"), false),
            ("users/bob/settings", settings("alice", "user"), false),
        ] {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("local/system_config");
            let db = crate::readers::ver0_system_config(&path);
            db.insert(key, value.as_bytes()).unwrap();
            db.flush().unwrap();
            drop(db);
            let result = super::super::prepare(
                root.path(),
                &root.path().join("security"),
                tempfile::tempdir().unwrap().path(),
            );
            match result {
                Ok(run) => assert!(accepted && run.changes.is_empty(), "{key} {value}"),
                Err(e) => assert!(
                    !accepted && e.unsupported && e.module == "identity-config" && e.area == key,
                    "{key} {value}: {e}"
                ),
            }
        }
    }
}

/// `resolver/cache/<escaped DID>/<slot>/{state,doc,metadata}`: the answers the Zone gives for DIDs it publishes
/// (msg-center's groups, control-panel's App DIDs). Nothing writes them again: a lost entry leaves the DID
/// unresolvable from other Zones until its owner publishes it again. Checked the way sys_config's resolver reads
/// them (`zone_did_resolver.rs`, `cache_answer` and `default_slot_answer`); `metadata` is free text it ignores.
pub(super) fn resolver_cache(ctx: &mut Context) -> Result<(), Failure> {
    use serde_json::Value;
    for (raw_key, bytes) in &ctx.snapshot {
        let Ok(key) = std::str::from_utf8(raw_key) else {
            continue;
        };
        let Some(rest) = key.strip_prefix("resolver/cache/") else {
            continue;
        };
        let parts: Vec<_> = rest.split('/').collect();
        let [did, slot, leaf] = parts.as_slice() else {
            return Err(ctx.unsupported(key, "unrecognized resolver cache key"));
        };
        if did.is_empty() || slot.is_empty() {
            return Err(ctx.unsupported(key, "unrecognized resolver cache key"));
        }
        let text = std::str::from_utf8(bytes).map_err(|e| ctx.unsupported(key, e))?;
        match *leaf {
            "metadata" => {}
            "doc" => drop(
                name_lib::EncodedDocument::from_str(text.to_owned())
                    .map_err(|e| ctx.unsupported(key, e))?,
            ),
            "state" => {
                let doc = ctx
                    .snapshot
                    .get(format!("resolver/cache/{did}/{slot}/doc").as_bytes())
                    .map(|doc| String::from_utf8_lossy(doc).into_owned());
                resolver_state(text, doc, slot).map_err(|e| ctx.unsupported(key, e))?;
            }
            _ => return Err(ctx.unsupported(key, "unrecognized resolver cache key")),
        }
    }
    return Ok(());

    fn resolver_state(state: &str, doc: Option<String>, slot: &str) -> Result<(), String> {
        let state: Value = serde_json::from_str(state).map_err(|e| e.to_string())?;
        let status = state["document_status"].as_str().ok_or("missing document_status")?;
        if status == "missing" {
            return Ok(());
        }
        if !matches!(status, "active" | "expired" | "revoked" | "tombstoned" | "migrated") {
            return Err(format!("unknown document_status {status}"));
        }
        // The `did` slot names the type of its document; without one it points at the slot of that type.
        let doc_type = match (slot, state.get("doc_type")) {
            ("did", None | Some(Value::Null)) => name_lib::DEFAULT_DID_DOC_TYPE,
            ("did", Some(Value::String(t))) if t.is_empty() || t == "did" => name_lib::DEFAULT_DID_DOC_TYPE,
            ("did", Some(Value::String(t))) => name_lib::DidDocType::from(t.as_str()),
            ("did", Some(_)) => return Err("doc_type must be a string".into()),
            (slot, _) => name_lib::DidDocType::from(slot),
        };
        if status == "active" && doc.is_none() && slot == "did" && doc_type != name_lib::DEFAULT_DID_DOC_TYPE {
            return Ok(());
        }
        for field in ["effective_owner", "migration_target"] {
            if let Some(did) = state[field].as_str() {
                DID::from_str(did).map_err(|e| format!("{field}: {e}"))?;
            }
        }
        if status == "migrated" && state["migration_target"].as_str().is_none() {
            return Err("migrated entry requires migration_target".into());
        }
        let Some(doc) = doc else {
            return if status == "active" { Err("active entry requires an inline doc".into()) } else { Ok(()) };
        };
        let doc = name_lib::EncodedDocument::from_str(doc).map_err(|e| e.to_string())?;
        if status == "active" && doc_type != name_lib::DidDocType::Info {
            let claims = doc.to_json_value().map_err(|e| e.to_string())?;
            if claims["iat"].as_u64().is_none() && claims["exp"].as_u64().is_none() {
                return Err("active document carries neither iat nor exp".into());
            }
        }
        Ok(())
    }
}
