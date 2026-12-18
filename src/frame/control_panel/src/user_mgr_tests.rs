use super::*;
use crate::image_data_url::png_data_url;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

#[derive(Default)]
struct InviteKv {
    data: Mutex<HashMap<String, (String, u64)>>,
    failed_read: Option<String>,
    before_commit: Mutex<Option<(String, String)>>,
    guard: Mutex<Option<(String, u64)>>,
    tx_calls: AtomicUsize,
}

impl InviteKv {
    fn put<T: Serialize>(&self, key: &str, value: &T) {
        self.data
            .lock()
            .unwrap()
            .insert(key.to_string(), (to_json(value).unwrap(), 1));
    }

    fn snapshot(&self) -> HashMap<String, (String, u64)> {
        self.data.lock().unwrap().clone()
    }

    fn read<T: serde::de::DeserializeOwned>(&self, key: &str) -> T {
        serde_json::from_str(&self.data.lock().unwrap()[key].0).unwrap()
    }
}

#[async_trait::async_trait]
impl AgentKv for InviteKv {
    async fn get(&self, key: &str) -> Result<Option<(String, u64)>, RPCErrors> {
        if self.failed_read.as_deref() == Some(key) {
            return Err(RPCErrors::ReasonError("read unavailable".to_string()));
        }
        Ok(self.data.lock().unwrap().get(key).cloned())
    }

    /// Direct children of `key`, as system-config lists them.
    async fn list(&self, key: &str) -> Result<Vec<String>, RPCErrors> {
        let prefix = format!("{}/", key.trim_end_matches('/'));
        let mut names: Vec<String> = self
            .data
            .lock()
            .unwrap()
            .keys()
            .filter_map(|key| key.strip_prefix(&prefix))
            .filter_map(|rest| rest.split('/').next())
            .map(str::to_string)
            .collect();
        names.sort();
        names.dedup();
        Ok(names)
    }

    async fn exec_tx(
        &self,
        actions: HashMap<String, KVAction>,
        main_key: Option<(String, u64)>,
    ) -> Result<(), RPCErrors> {
        self.tx_calls.fetch_add(1, Ordering::SeqCst);
        *self.guard.lock().unwrap() = main_key.clone();
        let mut data = self.data.lock().unwrap();
        if let Some((key, value)) = self.before_commit.lock().unwrap().take() {
            let version = data.get(&key).map_or(0, |(_, version)| *version) + 1;
            data.insert(key, (value, version));
        }
        if let Some((key, expected)) = main_key {
            if data.get(&key).map_or(0, |(_, version)| *version) != expected {
                return Err(RPCErrors::ReasonError("revision mismatch".to_string()));
            }
        }
        for (key, action) in &actions {
            if matches!(action, KVAction::Create(_)) && data.contains_key(key) {
                return Err(RPCErrors::ReasonError(format!("{key} exists")));
            }
        }
        for (key, action) in actions {
            let version = data.get(&key).map_or(0, |(_, version)| *version) + 1;
            match action {
                KVAction::Create(value) | KVAction::Update(value) => {
                    data.insert(key, (value, version));
                }
                KVAction::Remove => {
                    data.remove(&key);
                }
                _ => unreachable!(),
            }
        }
        Ok(())
    }
}

fn invitation_fixture() -> (UserInviteRecord, OwnerDocument) {
    let owner = generated_owner_config("alice", "Alice", &DID::new("bns", "home"), false)
        .unwrap()
        .0;
    let invite = UserInviteRecord {
        invite_id: "invite-alice".to_string(),
        created_by: "admin".to_string(),
        created_at: 1,
        expires_at: Some(100),
        state: "pending".to_string(),
        target_user_id: None,
        target_did: Some(owner.id.to_string()),
        show_name: Some("Invited Alice".to_string()),
        oauth_email: None,
        bind_existing: false,
        link_secret_digest: None,
        default_user_type: UserType::User,
        groups: vec!["family".to_string()],
        accepted_at: None,
        accepted_user_id: None,
    };
    (invite, owner)
}

#[tokio::test]
async fn google_enrollment_binds_only_the_confirmed_recipient_and_activates_canonical_account()
{
    let kv = InviteKv::default();
    let (mut invite, _) = invitation_fixture();
    let identity = crate::oauth::VerifiedOAuth {
        source_id: "google".into(),
        issuer: "https://accounts.google.com".into(),
        sub: "stable-alice".into(),
        email: "alice@gmail.com".into(),
        label: "alice".into(),
        did: "did:web:alice.google.com".into(),
        webhost: "google.com".into(),
    };
    invite.target_did = Some(identity.did.clone());
    invite.target_user_id = Some("alice".into());
    invite.oauth_email = Some(identity.email.clone());
    let reservation = |user: &str| {
        let mut settings = account(UserType::User, None, PasswordState::Unset);
        settings.user_id = user.into();
        settings.state = UserState::Pending;
        kv.put(&format!("users/{user}/settings"), &settings);
        kv.put(
            &format!("users/{user}/profile"),
            &profile_from_user_id(user),
        );
    };
    let path = invite_key(&invite.invite_id).unwrap();
    kv.put(&path, &invite);
    reservation("alice");
    let before = kv.snapshot();
    let zone = DID::new("web", "example.com");
    let wrong = crate::oauth::VerifiedOAuth {
        email: "another@gmail.com".into(),
        ..identity.clone()
    };
    assert!(
        activate_oauth_invite(&kv, &invite.invite_id, &wrong, &zone, 50)
            .await
            .is_err()
    );
    assert_eq!(kv.snapshot(), before);
    assert_eq!(
        activate_oauth_invite(&kv, &invite.invite_id, &identity, &zone, 50)
            .await
            .unwrap(),
        "alice"
    );
    let user: OwnerDocument = kv.read("users/alice/doc");
    assert_eq!(user.id.to_string(), "did:web:alice.example.com");
    assert_eq!(buckyos_api::owner_canonical_zone(&user), zone);
    assert_eq!(
        crate::oauth::bound_account_did(&kv, &identity.did)
            .await
            .unwrap(),
        Some(user.id.to_string())
    );
    assert!(
        activate_oauth_invite(&kv, &invite.invite_id, &identity, &zone, 50)
            .await
            .is_err()
    );
    invite.invite_id = "another".into();
    invite.target_user_id = Some("second".into());
    kv.put(&invite_key(&invite.invite_id).unwrap(), &invite);
    reservation("second");
    let before = kv.snapshot();
    assert!(
        activate_oauth_invite(&kv, &invite.invite_id, &identity, &zone, 50)
            .await
            .is_err()
    );
    assert_eq!(kv.snapshot(), before);
}

/// A password invitation of `carol` (Limited, group `family`) whose link carries the returned secret.
fn password_invitation(kv: &InviteKv) -> (UserInviteRecord, String) {
    let (mut invite, _) = invitation_fixture();
    let secret = name_lib::bearer_token::issue(PASSWORD_INVITE_SECRET_PREFIX);
    invite.target_did = None;
    invite.show_name = None;
    invite.target_user_id = Some("carol".into());
    invite.default_user_type = UserType::Limited;
    invite.link_secret_digest = Some(buckyos_api::invite_secret_digest(&secret));
    kv.put(&invite_key(&invite.invite_id).unwrap(), &invite);
    let mut reserved = account(UserType::Limited, None, PasswordState::Unset);
    reserved.state = UserState::Pending;
    reserved.password.clear();
    reserved.is_local = false;
    reserved.groups = invite.groups.clone();
    kv.put("users/carol/settings", &reserved);
    kv.put("users/carol/profile", &profile_from_user_id("carol"));
    (invite, secret)
}

#[tokio::test]
async fn password_invitation_activates_its_reservation_for_the_link_holder_once() {
    let kv = InviteKv::default();
    let (invite, secret) = password_invitation(&kv);
    let zone = DID::new("web", "example.com");
    let password = STANDARD.encode([9u8; 32]);
    let before = kv.snapshot();
    for (presented, hash, now) in [
        ("uinv_wrong", password.as_str(), 50),
        ("", password.as_str(), 50),
        (secret.as_str(), "not-a-digest", 50),
        (secret.as_str(), "", 50),
        (secret.as_str(), password.as_str(), 100),
    ] {
        assert!(accept_password_invitation(
            &kv,
            &invite.invite_id,
            presented,
            hash,
            None,
            &zone,
            now
        )
        .await
        .is_err());
    }
    assert_eq!(kv.snapshot(), before);

    let (user_id, accepted) = accept_password_invitation(
        &kv,
        &invite.invite_id,
        &secret,
        &password,
        Some("  Carol C.  ".into()),
        &zone,
        50,
    )
    .await
    .unwrap();
    assert_eq!(user_id, "carol");
    assert_eq!(accepted.state, "accepted");
    assert_eq!(accepted.accepted_user_id.as_deref(), Some("carol"));
    let settings: UserSettings = kv.read("users/carol/settings");
    assert!(matches!(settings.state, UserState::Active));
    assert_eq!(settings.user_type, UserType::Limited);
    assert_eq!(settings.password, password);
    assert!(settings.password_state.is_set());
    assert!(settings.is_local);
    assert_eq!(settings.groups, vec!["family".to_string()]);
    let document: OwnerDocument = kv.read("users/carol/doc");
    assert_eq!(document.id.to_string(), "did:web:carol.example.com");
    assert_eq!(buckyos_api::owner_canonical_zone(&document), zone);
    let profile: UserPrivateProfile = kv.read("users/carol/profile");
    assert_eq!(profile.did, document.id);
    assert_eq!(profile.display_name.as_deref(), Some("Carol C."));
    assert!(kv.snapshot().contains_key("security/carol/key"));
    assert!(kv
        .snapshot()
        .contains_key(&format!("{USER_INVITE_RECEIPTS_PREFIX}/{}", invite.invite_id)));

    let after = kv.snapshot();
    assert!(accept_password_invitation(
        &kv,
        &invite.invite_id,
        &secret,
        &password,
        None,
        &zone,
        60
    )
    .await
    .is_err());
    assert_eq!(kv.snapshot(), after);
}

#[tokio::test]
async fn password_invitation_respects_a_deleted_reservation_and_other_credentials() {
    let zone = DID::new("web", "example.com");
    let password = STANDARD.encode([9u8; 32]);

    // The administrator deleted the reserved account: the link no longer activates it.
    let kv = InviteKv::default();
    let (invite, secret) = password_invitation(&kv);
    let mut deleted: UserSettings = kv.read("users/carol/settings");
    deleted.state = UserState::Deleted;
    kv.put("users/carol/settings", &deleted);
    let before = kv.snapshot();
    assert!(accept_password_invitation(
        &kv,
        &invite.invite_id,
        &secret,
        &password,
        None,
        &zone,
        50
    )
    .await
    .is_err());
    assert_eq!(kv.snapshot(), before);

    // A DID or Google invitation never takes a password through this path, even with a
    // digest that matches.
    for google in [false, true] {
        let kv = InviteKv::default();
        let (mut invite, secret) = password_invitation(&kv);
        invite.target_did = Some("did:web:carol.google.com".into());
        if google {
            invite.oauth_email = Some("carol@gmail.com".into());
        }
        kv.put(&invite_key(&invite.invite_id).unwrap(), &invite);
        let before = kv.snapshot();
        assert!(accept_password_invitation(
            &kv,
            &invite.invite_id,
            &secret,
            &password,
            None,
            &zone,
            50
        )
        .await
        .is_err());
        assert_eq!(kv.snapshot(), before);
    }

    // Nor is a password invitation accepted by a DID proof.
    let kv = InviteKv::default();
    let (invite, _) = password_invitation(&kv);
    let owner = generated_owner_config("carol", "Carol", &DID::new("bns", "home"), false)
        .unwrap()
        .0;
    let before = kv.snapshot();
    assert!(
        accept_user_invitation(&kv, &invite.invite_id, &owner, &zone, &password, 50)
            .await
            .is_err()
    );
    assert_eq!(kv.snapshot(), before);
}

#[test]
fn invite_views_never_carry_the_link_secret_digest() {
    let (mut invite, _) = invitation_fixture();
    invite.link_secret_digest = Some("digest".into());
    let view = serde_json::to_value(invite_view(invite)).unwrap();
    assert!(view.get("link_secret_digest").is_none());
}

#[tokio::test]
async fn acceptance_does_not_reactivate_a_concurrently_suspended_reservation() {
    let (mut invite, owner) = invitation_fixture();
    let mut settings = account(UserType::User, None, PasswordState::Unset);
    settings.user_id = "alice".into();
    settings.state = UserState::Suspended("blocked".into());
    let kv = InviteKv {
        before_commit: Mutex::new(Some((
            "users/alice/settings".into(),
            to_json(&settings).unwrap(),
        ))),
        ..Default::default()
    };
    invite.target_user_id = Some("alice".into());
    kv.put(&invite_key(&invite.invite_id).unwrap(), &invite);
    settings.state = UserState::Pending;
    kv.put("users/alice/settings", &settings);
    assert!(accept_user_invitation(
        &kv,
        &invite.invite_id,
        &owner,
        &DID::new("web", "example.com"),
        "",
        50
    )
    .await
    .is_err());
    assert!(matches!(
        kv.read::<UserSettings>("users/alice/settings").state,
        UserState::Suspended(_)
    ));
    assert_eq!(
        kv.read::<UserInviteRecord>(&invite_key(&invite.invite_id).unwrap())
            .state,
        "pending"
    );
}

#[tokio::test]
async fn invite_accept_creates_all_records_and_consumes_invite_in_one_cas() {
    let (invite, owner) = invitation_fixture();
    let kv = InviteKv::default();
    let path = format!("{USER_INVITE_PREFIX}/{}", invite.invite_id);
    kv.put(&path, &invite);
    let password = STANDARD.encode([7u8; 32]);
    let (user_id, accepted) = accept_user_invitation(
        &kv,
        &invite.invite_id,
        &owner,
        &DID::new("web", "a.example"),
        &password,
        50,
    )
    .await
    .unwrap();

    assert_eq!(user_id, "alice");
    assert_eq!(kv.tx_calls.load(Ordering::SeqCst), 1);
    assert_eq!(*kv.guard.lock().unwrap(), Some((path.clone(), 1)));
    assert_eq!(kv.snapshot().len(), 7);
    let settings: UserSettings = kv.read("users/alice/settings");
    assert!(matches!(settings.state, UserState::Active));
    assert_eq!(settings.password, password);
    assert!(settings.password_state.is_set());
    assert!(settings.is_local);
    assert_eq!(settings.groups, invite.groups);
    let document: OwnerDocument = kv.read("users/alice/doc");
    assert_eq!(document.id.to_string(), "did:web:alice.a.example");
    assert_eq!(
        buckyos_api::owner_canonical_zone(&document),
        DID::new("web", "a.example")
    );
    let profile: UserPrivateProfile = kv.read("users/alice/profile");
    assert_eq!(profile.did, document.id);
    assert_eq!(profile.display_name.as_deref(), Some("Invited Alice"));
    assert_eq!(accepted.state, "accepted");
    assert_eq!(accepted.accepted_at, Some(50));
    let saved: UserInviteRecord = kv.read(&path);
    assert_eq!(saved.accepted_user_id.as_deref(), Some("alice"));
}

#[tokio::test]
async fn invite_accept_activates_only_its_own_reserved_pending_account() {
    let (mut invite, owner) = invitation_fixture();
    invite.target_user_id = Some("reserved".to_string());
    let kv = InviteKv::default();
    kv.put(
        &format!("{USER_INVITE_PREFIX}/{}", invite.invite_id),
        &invite,
    );
    let mut pending = account(UserType::Limited, None, PasswordState::Unset);
    pending.user_id = "reserved".to_string();
    pending.state = UserState::Pending;
    pending.password.clear();
    kv.put("users/reserved/settings", &pending);
    kv.put("users/reserved/profile", &profile_from_user_id("reserved"));

    let (user_id, _) = accept_user_invitation(
        &kv,
        &invite.invite_id,
        &owner,
        &DID::new("web", "a.example"),
        "",
        50,
    )
    .await
    .unwrap();
    assert_eq!(user_id, "reserved");
    assert_eq!(kv.snapshot().len(), 7);
    let settings: UserSettings = kv.read("users/reserved/settings");
    assert!(matches!(settings.state, UserState::Active));
    assert_eq!(settings.user_type, UserType::User);
    assert!(!settings.password_state.is_set());
    assert_eq!(
        kv.read::<OwnerDocument>("users/reserved/doc")
            .id
            .to_string(),
        "did:web:reserved.a.example"
    );
}

#[tokio::test]
async fn invite_accept_cannot_claim_another_reservation_or_existing_account() {
    for reserved_by_this_invite in [false, true] {
        let (mut invite, owner) = invitation_fixture();
        if reserved_by_this_invite {
            invite.target_user_id = Some("alice".to_string());
        }
        let kv = InviteKv::default();
        kv.put(
            &format!("{USER_INVITE_PREFIX}/{}", invite.invite_id),
            &invite,
        );
        let mut settings = account(UserType::User, None, PasswordState::Unset);
        settings.user_id = "alice".to_string();
        settings.state = if reserved_by_this_invite {
            UserState::Active
        } else {
            UserState::Pending
        };
        kv.put("users/alice/settings", &settings);
        let before = kv.snapshot();

        assert!(accept_user_invitation(
            &kv,
            &invite.invite_id,
            &owner,
            &DID::new("web", "a.example"),
            "",
            50
        )
        .await
        .is_err());
        assert_eq!(kv.snapshot(), before);
        assert_eq!(kv.tx_calls.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn invite_accept_preserves_all_records_when_a_read_fails() {
    let (invite, owner) = invitation_fixture();
    let path = format!("{USER_INVITE_PREFIX}/{}", invite.invite_id);
    for key in [&path, "users/alice/settings"] {
        let kv = InviteKv {
            failed_read: Some(key.to_string()),
            ..Default::default()
        };
        kv.put(&path, &invite);
        kv.put(
            "users/alice/settings",
            &account(UserType::Admin, None, PasswordState::Set),
        );
        let before = kv.snapshot();

        let error = accept_user_invitation(
            &kv,
            &invite.invite_id,
            &owner,
            &DID::new("web", "a.example"),
            "",
            50,
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("read unavailable"));
        assert_eq!(kv.snapshot(), before);
        assert_eq!(kv.tx_calls.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn invite_accept_rejects_wrong_did_expiry_replay_and_bad_password_before_writing() {
    for condition in ["wrong_did", "expired", "accepted", "bad_password"] {
        let (mut invite, owner) = invitation_fixture();
        let password = match condition {
            "wrong_did" => {
                invite.target_did = Some("did:bns:bob".to_string());
                ""
            }
            "expired" => {
                invite.expires_at = Some(49);
                ""
            }
            "accepted" => {
                invite.state = "accepted".to_string();
                ""
            }
            _ => "not-a-password-hash",
        };
        let kv = InviteKv::default();
        kv.put(
            &format!("{USER_INVITE_PREFIX}/{}", invite.invite_id),
            &invite,
        );
        let before = kv.snapshot();

        assert!(
            accept_user_invitation(
                &kv,
                &invite.invite_id,
                &owner,
                &DID::new("web", "a.example"),
                password,
                50
            )
            .await
            .is_err(),
            "{condition}"
        );
        assert_eq!(kv.snapshot(), before, "{condition}");
        assert_eq!(kv.tx_calls.load(Ordering::SeqCst), 0, "{condition}");
    }
}

#[tokio::test]
async fn invite_accept_record_collision_rolls_back_every_invitation_write() {
    for suffix in ["settings", "doc", "profile"] {
        let (invite, owner) = invitation_fixture();
        let path = format!("{USER_INVITE_PREFIX}/{}", invite.invite_id);
        let collision_key = format!("users/alice/{suffix}");
        let collision_value = "concurrently created record".to_string();
        let kv = InviteKv {
            before_commit: Mutex::new(Some((collision_key.clone(), collision_value.clone()))),
            ..Default::default()
        };
        kv.put(&path, &invite);
        let mut expected = kv.snapshot();
        expected.insert(collision_key, (collision_value, 1));

        assert!(
            accept_user_invitation(
                &kv,
                &invite.invite_id,
                &owner,
                &DID::new("web", "a.example"),
                "",
                50
            )
            .await
            .is_err(),
            "{suffix}"
        );
        assert_eq!(kv.snapshot(), expected, "{suffix}");
        assert_eq!(kv.read::<UserInviteRecord>(&path).state, "pending");
    }
}

#[tokio::test]
async fn invite_accept_cas_rejects_an_invitation_consumed_after_reading() {
    let (invite, mut owner) = invitation_fixture();
    owner.name = "second-account".to_string();
    let path = format!("{USER_INVITE_PREFIX}/{}", invite.invite_id);
    let mut consumed = invite.clone();
    consumed.state = "accepted".to_string();
    consumed.accepted_user_id = Some("first-account".to_string());
    let kv = InviteKv {
        before_commit: Mutex::new(Some((path.clone(), to_json(&consumed).unwrap()))),
        ..Default::default()
    };
    kv.put(&path, &invite);

    let error = accept_user_invitation(
        &kv,
        &invite.invite_id,
        &owner,
        &DID::new("web", "a.example"),
        "",
        50,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("revision mismatch"));
    assert_eq!(kv.snapshot().len(), 1);
    assert_eq!(
        kv.read::<UserInviteRecord>(&path)
            .accepted_user_id
            .as_deref(),
        Some("first-account")
    );
    assert_eq!(*kv.guard.lock().unwrap(), Some((path, 1)));
}

#[test]
fn local_profile_fields_win_over_did_document_defaults() {
    let merged = merge_profile_values(
        Some(
            json!({ "did": "did:bns:alice", "avatar": "data:image/png;base64,LOCAL", "bio": " " }),
        ),
        Some(
            json!({ "avatar": "https://doc/a.png", "bio": "From doc", "display_name": "Alice" }),
        ),
    );
    assert_eq!(merged["avatar"], "data:image/png;base64,LOCAL");
    assert_eq!(merged["bio"], "From doc");
    assert_eq!(merged["display_name"], "Alice");
    assert_eq!(merged["did"], "did:bns:alice");

    let cleared = merge_profile_values(
        Some(json!({ "did": "did:bns:alice" })),
        Some(json!({ "avatar": "https://doc/a.png" })),
    );
    assert_eq!(cleared["avatar"], "https://doc/a.png");
}

#[test]
fn profile_patch_distinguishes_keep_set_and_clear() {
    let mut profile = profile_from_user_id("alice");
    profile.bio = Some("Old bio".to_string());
    profile.avatar = Some("https://old/avatar.png".to_string());
    let avatar = png_data_url(96, 96);
    let req = RPCRequest::new(
        "user.profile.set",
        json!({ "avatar": avatar, "display_name": " Alice ", "website": "https://a.example" }),
    );
    apply_profile_text_patch(&mut profile, &req).unwrap();
    assert_eq!(profile.avatar.as_deref(), Some(avatar.as_str()));
    assert_eq!(profile.display_name.as_deref(), Some("Alice"));
    assert_eq!(profile.bio.as_deref(), Some("Old bio"));
    assert_eq!(profile.links["website"].url, "https://a.example");

    let req = RPCRequest::new(
        "user.profile.set",
        json!({ "avatar": null, "bio": "", "website": null }),
    );
    apply_profile_text_patch(&mut profile, &req).unwrap();
    assert_eq!(profile.avatar, None);
    assert_eq!(profile.bio, None);
    assert!(!profile.links.contains_key("website"));
    assert_eq!(profile.display_name.as_deref(), Some("Alice"));

    let req = RPCRequest::new(
        "user.profile.set",
        json!({ "avatar": "https://example.com/a.png" }),
    );
    assert!(apply_profile_text_patch(&mut profile, &req).is_err());
    let req = RPCRequest::new("user.profile.set", json!({ "bio": 1 }));
    assert!(apply_profile_text_patch(&mut profile, &req).is_err());
}

#[test]
fn only_assignable_user_types_are_accepted() {
    assert_eq!(parse_user_type("Admin").unwrap(), UserType::Admin);
    assert_eq!(parse_user_type("user").unwrap(), UserType::User);
    assert_eq!(parse_user_type(" limited ").unwrap(), UserType::Limited);
    for raw in ["root", "guest", "external", ""] {
        assert!(parse_user_type(raw).is_err(), "{raw}");
    }
}

#[test]
fn account_options_report_overrides_and_effective_values() {
    let mut settings = UserSettings {
        user_id: "carol".to_string(),
        user_type: UserType::Limited,
        password: String::new(),
        state: UserState::Active,
        res_pool_id: "default".to_string(),
        is_local: true,
        allow_password_change: None,
        allow_contact_edit: None,
        groups: vec!["customer".to_string()],
        password_state: buckyos_api::PasswordState::Set,
    };
    let value = settings_options_value(&settings);
    assert_eq!(value["groups"], json!(["customer"]));
    assert_eq!(value["allow_contact_edit"], Value::Null);
    assert_eq!(value["can_edit_contacts"], false);
    assert_eq!(value["can_change_password"], false);
    settings.allow_contact_edit = Some(true);
    assert_eq!(settings_options_value(&settings)["can_edit_contacts"], true);
    assert!(default_contact_settings(None).tags.is_empty());
}

#[test]
fn invitations_bring_in_user_or_limited_accounts_only() {
    assert_eq!(invite_user_type(None).unwrap(), UserType::User);
    assert_eq!(
        invite_user_type(Some("limited")).unwrap(),
        UserType::Limited
    );
    for raw in ["admin", "Admin", "root"] {
        assert!(
            matches!(
                invite_user_type(Some(raw)),
                Err(RPCErrors::ParseRequestError(_))
            ),
            "{raw}"
        );
    }
}

fn caller(user: &str, user_type: UserType, sudo: bool) -> RpcAuthPrincipal {
    RpcAuthPrincipal {
        username: user.to_string(),
        owner_user_id: user.to_string(),
        authenticated_app_id: "control-panel".to_string(),
        user_type,
        owner_did: String::new(),
        is_user_session: true,
        is_control_panel_session: true,
        principal_kind: buckyos_api::TokenPrincipalKind::User,
        agent_permission_mode: None,
        session: crate::PrincipalSession {
            ceiling: buckyos_api::SessionCeiling::for_user_type(user_type),
            is_sudo: sudo,
            ..Default::default()
        },
    }
}

#[test]
fn invite_accept_requires_the_document_owners_federated_user_session() {
    let did = DID::new("bns", "alice");
    assert!(require_invite_owner_session(None, &did).is_err());
    let mut principal = caller("alice", UserType::User, false);
    principal.owner_did = did.to_string();
    for method in [
        None,
        Some(buckyos_api::AuthMethod::Password),
        Some(buckyos_api::AuthMethod::ExclusiveInvite),
        Some(buckyos_api::AuthMethod::Assertion),
    ] {
        principal.session.auth_method = method;
        assert!(require_invite_owner_session(Some(&principal), &did).is_err());
    }
    principal.session.auth_method = Some(buckyos_api::AuthMethod::DidFederation);
    assert!(require_invite_owner_session(Some(&principal), &did).is_ok());
    assert!(require_invite_owner_session(Some(&principal), &DID::new("bns", "bob")).is_err());
    principal.session.is_external = true;
    principal.session.ceiling = buckyos_api::SessionCeiling::external();
    assert!(require_invite_owner_session(Some(&principal), &did).is_ok());
    principal.is_control_panel_session = false;
    assert!(require_invite_owner_session(Some(&principal), &did).is_err());
    principal.is_control_panel_session = true;
    principal.is_user_session = false;
    assert!(require_invite_owner_session(Some(&principal), &did).is_err());
}

fn account(user_type: UserType, allow: Option<bool>, state: PasswordState) -> UserSettings {
    UserSettings {
        user_id: "carol".to_string(),
        user_type,
        password: "x".to_string(),
        state: UserState::Active,
        res_pool_id: "default".to_string(),
        is_local: true,
        allow_password_change: allow,
        allow_contact_edit: None,
        groups: Vec::new(),
        password_state: state,
    }
}

#[test]
fn password_change_needs_a_control_panel_session_the_override_and_sudo() {
    let set = PasswordState::Set;
    let carol = |user_type| caller("carol", user_type, false);
    // Limited: refused by default, allowed by the override, without sudo.
    assert!(matches!(
        password_change_allowed(
            &carol(UserType::Limited),
            "carol",
            &account(UserType::Limited, None, set),
            None
        ),
        Err(RPCErrors::NoPermission(_))
    ));
    assert!(password_change_allowed(
        &carol(UserType::Limited),
        "carol",
        &account(UserType::Limited, Some(true), set),
        None
    )
    .is_ok());
    // A User re-proves the password with sudo.
    assert!(matches!(
        password_change_allowed(
            &carol(UserType::User),
            "carol",
            &account(UserType::User, None, set),
            None
        ),
        Err(RPCErrors::NoPermission(_))
    ));
    assert!(password_change_allowed(
        &caller("carol", UserType::User, true),
        "carol",
        &account(UserType::User, None, set),
        None
    )
    .is_ok());
    // Never from a session of another target (an App holding the user's session).
    let mut app_session = caller("carol", UserType::User, true);
    app_session.is_control_panel_session = false;
    let error =
        password_change_allowed(&app_session, "carol", &account(UserType::User, None, set), None)
            .unwrap_err();
    assert_eq!(
        AccessDenial::from_rpc_error(&error).map(|denial| denial.reason),
        Some(DenyReason::SessionKindNotAllowed)
    );
    assert!(matches!(
        password_change_allowed(
            &carol(UserType::User),
            "carol",
            &account(UserType::User, Some(false), set),
            None
        ),
        Err(RPCErrors::NoPermission(_))
    ));
    // The first password is not a change.
    let error = password_change_allowed(
        &carol(UserType::Limited),
        "carol",
        &account(UserType::Limited, Some(true), PasswordState::Unset),
        None,
    )
    .unwrap_err();
    assert_eq!(
        AccessDenial::from_rpc_error(&error).map(|denial| denial.reason),
        Some(DenyReason::CredentialState)
    );
    // Another account: an admin with a sudo session only.
    let target = account(UserType::Limited, None, set);
    assert!(password_change_allowed(
        &caller("devtest", UserType::Admin, true),
        "carol",
        &target,
        None
    )
    .is_ok());
    assert!(matches!(
        password_change_allowed(
            &caller("devtest", UserType::Admin, false),
            "carol",
            &target,
            None
        ),
        Err(RPCErrors::NoPermission(_))
    ));
    assert!(matches!(
        password_change_allowed(&caller("bob", UserType::User, true), "carol", &target, None),
        Err(RPCErrors::NoPermission(_))
    ));
    // The Zone owner's password: the owner only, never another admin.
    let owner = account(UserType::Admin, None, set);
    assert!(matches!(
        password_change_allowed(
            &caller("devtest", UserType::Admin, true),
            "carol",
            &owner,
            Some("carol")
        ),
        Err(RPCErrors::NoPermission(_))
    ));
    // The owner's own sudo session from an owner-key statement (`sudo_by_jwt`).
    let mut owner_key_sudo = caller("carol", UserType::Admin, true);
    owner_key_sudo.session.auth_method = Some(buckyos_api::AuthMethod::Assertion);
    assert!(password_change_allowed(&owner_key_sudo, "carol", &owner, Some("carol")).is_ok());
    assert!(password_change_allowed(
        &caller("devtest", UserType::Admin, true),
        "carol",
        &target,
        Some("alice")
    )
    .is_ok());
}

#[test]
fn password_hash_must_be_a_sha256_digest() {
    assert!(validate_password_hash("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=").is_ok());
    assert!(validate_password_hash("").is_err());
    assert!(validate_password_hash("not-base64").is_err());
    assert!(validate_password_hash("YQ==").is_err());
}

#[test]
fn committed_create_reports_pending_rbac_refresh_as_success() {
    let result = user_create_result(
        "alice",
        &UserType::User,
        Err(RPCErrors::ReasonError("scheduler unavailable".to_string())),
    );
    assert_eq!(result["ok"], true);
    assert_eq!(result["created"], true);
    assert_eq!(result["rbac_refreshed"], false);
    assert!(result["warning"]
        .as_str()
        .unwrap()
        .contains("RBAC refresh is pending"));
}

#[tokio::test]
async fn deletion_reserves_the_name_and_restoration_preserves_the_account() {
    let kv = InviteKv::default();
    let mut original = account(UserType::User, Some(true), PasswordState::Set);
    original.groups = vec!["family".to_string()];
    let (actions, _) =
        new_account_actions(&original, "Carol", &DID::new("bns", "home"), true).unwrap();
    kv.exec_tx(actions, None).await.unwrap();
    kv.put("users/carol/apps/notes/spec", &json!({"owner": "carol"}));
    let before = kv.snapshot();
    let admin = caller("devtest", UserType::Admin, true);

    let state = save_user_state(&kv, &admin, "carol", UserState::Deleted)
        .await
        .unwrap();
    assert!(matches!(state, UserState::Deleted));
    assert!(matches!(
        kv.read::<UserSettings>("users/carol/settings").state,
        UserState::Deleted
    ));
    let error = require_user_not_deleted(&kv, "carol").await.unwrap_err();
    assert!(error.to_string().contains("user_deleted:"));
    assert!(error.to_string().contains("user.change_state"));
    let deleted = kv.snapshot();
    for (key, value) in &before {
        if key != "users/carol/settings" {
            assert_eq!(deleted.get(key), Some(value), "{key}");
        }
    }
    let (replacement, _) =
        new_account_actions(&original, "New Carol", &DID::new("bns", "home"), true).unwrap();
    assert!(kv.exec_tx(replacement, None).await.is_err());
    assert_eq!(kv.snapshot(), deleted);

    let state = save_user_state(&kv, &admin, "carol", UserState::Active)
        .await
        .unwrap();
    assert!(matches!(state, UserState::Active));
    let restored = kv.snapshot();
    assert_eq!(restored.len(), before.len());
    for (key, (value, version)) in before {
        assert_eq!(restored[&key].0, value, "{key}");
        assert_eq!(
            restored[&key].1,
            version + u64::from(key == "users/carol/settings") * 2,
            "{key}"
        );
    }
}

#[tokio::test]
async fn state_changes_require_admin_and_protect_root_and_self() {
    for target in ["root", "devtest", "owner"] {
        for state in [
            UserState::Deleted,
            UserState::Suspended("test".to_string()),
            UserState::Banned("test".to_string()),
            UserState::Pending,
        ] {
            let kv = InviteKv::default();
            let user_type = if target == "devtest" {
                UserType::Admin
            } else {
                UserType::Root
            };
            let mut settings = account(user_type, None, PasswordState::Set);
            settings.user_id = target.to_string();
            kv.put(&format!("users/{target}/settings"), &settings);
            let before = kv.snapshot();
            assert!(save_user_state(
                &kv,
                &caller("devtest", UserType::Admin, true),
                target,
                state
            )
            .await
            .is_err());
            assert_eq!(kv.snapshot(), before);
            assert_eq!(kv.tx_calls.load(Ordering::SeqCst), 0);
        }
    }
    for user_type in [UserType::User, UserType::Limited] {
        let kv = InviteKv::default();
        let mut deleted = account(UserType::User, None, PasswordState::Set);
        deleted.state = UserState::Deleted;
        kv.put("users/carol/settings", &deleted);
        let before = kv.snapshot();
        assert!(save_user_state(
            &kv,
            &caller("bob", user_type, true),
            "carol",
            UserState::Active
        )
        .await
        .is_err());
        assert_eq!(kv.snapshot(), before);
        assert_eq!(kv.tx_calls.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn state_change_does_not_overwrite_a_concurrent_account_change() {
    let mut updated = account(UserType::Limited, Some(false), PasswordState::Set);
    updated.password = "new password".to_string();
    let path = "users/carol/settings";
    let updated_json = to_json(&updated).unwrap();
    let kv = InviteKv {
        before_commit: Mutex::new(Some((path.to_string(), updated_json.clone()))),
        ..Default::default()
    };
    kv.put(path, &account(UserType::User, None, PasswordState::Set));
    let error = save_user_state(
        &kv,
        &caller("devtest", UserType::Admin, true),
        "carol",
        UserState::Deleted,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("revision mismatch"));
    assert_eq!(kv.snapshot()[path], (updated_json, 2));
}

#[tokio::test]
async fn state_changes_and_deleted_name_checks_fail_closed_on_read_errors() {
    let path = "users/carol/settings";
    let kv = InviteKv {
        failed_read: Some(path.to_string()),
        ..Default::default()
    };
    kv.put(path, &account(UserType::User, None, PasswordState::Set));
    let before = kv.snapshot();
    assert!(save_user_state(
        &kv,
        &caller("devtest", UserType::Admin, true),
        "carol",
        UserState::Deleted
    )
    .await
    .is_err());
    assert!(require_user_not_deleted(&kv, "carol").await.is_err());
    assert_eq!(kv.snapshot(), before);
    assert_eq!(kv.tx_calls.load(Ordering::SeqCst), 0);
    assert!(require_user_not_deleted(&InviteKv::default(), "carol")
        .await
        .is_ok());
}

fn did(value: &str) -> DID {
    DID::from_str(value).unwrap()
}

fn account_settings(user_id: &str, user_type: UserType, state: UserState) -> UserSettings {
    UserSettings {
        user_id: user_id.to_string(),
        user_type,
        password: String::new(),
        state,
        res_pool_id: "default".to_string(),
        is_local: true,
        allow_password_change: None,
        allow_contact_edit: None,
        groups: Vec::new(),
        password_state: PasswordState::Unset,
    }
}

#[test]
fn only_native_dids_can_be_bound() {
    let settings = buckyos_api::SsoSettings::default();
    assert_eq!(
        bindable_did(&settings, " did:web:zone-b.example ").unwrap(),
        did("did:web:zone-b.example")
    );
    assert!(bindable_did(&settings, "did:bns:bob").is_ok());
    // A bare hostname names its did:web DID.
    assert_eq!(bindable_did(&settings, "zone-b.example").unwrap(), did("did:web:zone-b.example"));
    for raw in ["did:web:bob.google.com", "did:web:*.example", " "] {
        assert!(
            matches!(bindable_did(&settings, raw), Err(RPCErrors::ParseRequestError(_))),
            "{raw}"
        );
    }
}

/// Z1-5: an administrator binds a DID of another Zone to an account of any type here,
/// lists and removes the binding; verify-hub reads `native_login_binding_key(did)`.
#[tokio::test]
async fn did_bindings_map_a_foreign_did_to_one_account_and_can_be_removed() {
    let kv = InviteKv::default();
    let bob = did("did:web:bob.example");
    for (user_id, user_type, state) in [
        ("zone-b", UserType::Limited, UserState::Active),
        ("carol", UserType::User, UserState::Suspended("paused".into())),
        ("root", UserType::Root, UserState::Active),
        ("gone", UserType::User, UserState::Deleted),
    ] {
        kv.put(&format!("users/{user_id}/settings"), &account_settings(user_id, user_type, state));
    }
    kv.put("users/carol/doc", &json!({"id": "did:web:carol.example"}));

    let record = bind_did_to_account(&kv, &bob, "zone-b", "admin", 10).await.unwrap();
    assert_eq!(
        record,
        DidBindingRecord {
            did: bob.to_string(),
            user_id: "zone-b".into(),
            created_by: "admin".into(),
            created_at: 10
        }
    );
    assert_eq!(kv.read::<String>(&buckyos_api::native_login_binding_key(&bob.to_string())), "zone-b");
    assert_eq!(*kv.guard.lock().unwrap(), Some(("users/zone-b/settings".to_string(), 1)));

    // One DID, one account; an account's own DID is never bound to another.
    let denied = |result: Result<DidBindingRecord, RPCErrors>| matches!(result, Err(RPCErrors::NoPermission(_)));
    assert!(denied(bind_did_to_account(&kv, &bob, "carol", "admin", 11).await));
    assert!(denied(bind_did_to_account(&kv, &did("did:web:carol.example"), "zone-b", "admin", 11).await));
    // Any type but root; a suspended account may be bound (it signs in once Active again).
    assert!(denied(bind_did_to_account(&kv, &did("did:web:dave.example"), "root", "admin", 11).await));
    assert!(denied(bind_did_to_account(&kv, &did("did:web:dave.example"), "gone", "admin", 11).await));
    assert!(bind_did_to_account(&kv, &did("did:web:dave.example"), "nobody", "admin", 11).await.is_err());
    let dave = bind_did_to_account(&kv, &did("did:web:dave.example"), "carol", "admin", 12).await.unwrap();

    assert_eq!(list_did_bindings(&kv, None).await.unwrap(), vec![dave.clone(), record.clone()]);
    assert_eq!(list_did_bindings(&kv, Some("zone-b")).await.unwrap(), vec![record.clone()]);

    assert_eq!(unbind_did(&kv, &bob).await.unwrap(), record);
    let snapshot = kv.snapshot();
    assert!(!snapshot.contains_key(&buckyos_api::native_login_binding_key(&bob.to_string())));
    assert!(!snapshot.contains_key(&did_binding_key(&bob.to_string())));
    assert!(snapshot.contains_key("users/zone-b/settings"));
    assert!(unbind_did(&kv, &bob).await.is_err());
    // The DID is free again.
    assert!(bind_did_to_account(&kv, &bob, "zone-b", "admin", 13).await.is_ok());

    // A login mapping that no longer names the bound account (an invitation rebound the
    // DID) is left alone; only the administrator's record goes.
    kv.put(&buckyos_api::native_login_binding_key("did:web:dave.example"), &"someone-else");
    unbind_did(&kv, &did("did:web:dave.example")).await.unwrap();
    assert_eq!(
        kv.read::<String>(&buckyos_api::native_login_binding_key("did:web:dave.example")),
        "someone-else"
    );
}

/// `user.create` with `bound_did`: the account and its binding commit together or not at all.
#[tokio::test]
async fn a_new_account_and_its_did_binding_commit_in_one_transaction() {
    let kv = InviteKv::default();
    let zone = DID::new("bns", "home");
    let bob = did("did:web:bob.example");
    let settings = account_settings("zone-b", UserType::Limited, UserState::Active);
    let (mut tx, _) = new_account_actions(&settings, "Zone B", &zone, true).unwrap();
    let (binding, _) = did_binding_actions(&kv, &bob, "zone-b", "admin", 1).await.unwrap();
    tx.extend(binding);
    kv.exec_tx(tx, None).await.unwrap();
    assert_eq!(kv.read::<UserSettings>("users/zone-b/settings").password_state, PasswordState::Unset);
    assert_eq!(kv.read::<String>(&buckyos_api::native_login_binding_key(&bob.to_string())), "zone-b");

    // The DID is taken: the second account is refused before anything is written ...
    assert!(did_binding_actions(&kv, &bob, "zone-c", "admin", 2).await.is_err());
    // ... and one bound concurrently fails the whole transaction.
    let carol = did("did:web:carol.example");
    let settings = account_settings("zone-c", UserType::Limited, UserState::Active);
    let (mut tx, _) = new_account_actions(&settings, "Zone C", &zone, true).unwrap();
    let (binding, _) = did_binding_actions(&kv, &carol, "zone-c", "admin", 2).await.unwrap();
    tx.extend(binding);
    kv.put(&buckyos_api::native_login_binding_key(&carol.to_string()), &"zone-b");
    assert!(kv.exec_tx(tx, None).await.is_err());
    assert!(!kv.snapshot().contains_key("users/zone-c/settings"));
}

#[test]
fn committed_state_changes_report_pending_rbac_refresh_as_success() {
    for state in [UserState::Deleted, UserState::Active] {
        let result = user_state_result(
            "carol",
            &state,
            Err(RPCErrors::ReasonError("scheduler unavailable".to_string())),
        );
        assert_eq!(result["ok"], true);
        assert_eq!(result["user_id"], "carol");
        assert_eq!(result["state"], json!(state));
        assert_eq!(result["rbac_refreshed"], false);
        let warning = result["warning"].as_str().unwrap();
        assert!(warning.contains("RBAC refresh is pending"));
        assert!(warning.contains("scheduler unavailable"));
        let result = user_state_result("carol", &state, Ok(()));
        assert_eq!(result["ok"], true);
        assert_eq!(result["state"], json!(state));
        assert_eq!(result["rbac_refreshed"], true);
        assert!(result.get("warning").is_none());
    }
}
