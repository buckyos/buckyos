use super::super::testing::*;
use super::*;
use buckyos_api::{
    bind_token_principal_kind, SystemServiceId, TOKEN_TARGET_KIND_CLAIM, TOKEN_USE_CLAIM,
};
use cyfs_dns_provider::RecordType;
use cyfs_identity_cert::CertManager;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

const DOMAIN: &str = "home.example.com";

#[derive(Default)]
struct FakeZone {
    hosting: Mutex<Option<DomainHosting>>,
    certs: Mutex<Vec<Value>>,
    notices: Mutex<BTreeMap<String, String>>,
    withdrawn: Mutex<Vec<String>>,
    withdraw_fails: AtomicBool,
    restarted: Mutex<Vec<String>>,
    read_only: AtomicBool,
    authorized: Mutex<Vec<bool>>,
}

#[async_trait]
impl ZoneAccess for FakeZone {
    async fn authorize(&self, token: Option<&str>, sudo: bool) -> Result<(), RPCErrors> {
        self.authorized.lock().unwrap().push(sudo);
        token
            .map(|_| ())
            .ok_or_else(|| RPCErrors::InvalidToken("missing".to_string()))
    }

    async fn hosting(&self) -> Result<Option<DomainHosting>, String> {
        Ok(self.hosting.lock().unwrap().clone())
    }

    async fn set_hosting(&self, hosting: &DomainHosting) -> Result<(), String> {
        if self.read_only.load(Ordering::Relaxed) {
            return Err("no permission".to_string());
        }
        *self.hosting.lock().unwrap() = Some(hosting.clone());
        Ok(())
    }

    async fn cert_status(&self) -> Result<Vec<Value>, String> {
        Ok(self.certs.lock().unwrap().clone())
    }

    async fn restart_cert(&self, host: &str) -> Result<(), String> {
        self.restarted.lock().unwrap().push(host.to_string());
        Ok(())
    }

    async fn notify_owner(
        &self,
        notice: &str,
        vars: &[(&str, &str)],
        key: String,
    ) -> Result<String, String> {
        let text = |key: String| buckyos_api::notice_text("en", &key, vars);
        assert!(!text(format!("domain.{notice}_text")).contains('{'));
        let title = text(format!("domain.{notice}"));
        self.notices.lock().unwrap().insert(key.clone(), title);
        Ok(format!("nt:{key}"))
    }

    async fn withdraw_notice(&self, notify_id: &str) -> Result<(), String> {
        if self.withdraw_fails.load(Ordering::Relaxed) {
            return Err("msg-center is away".to_string());
        }
        self.withdrawn.lock().unwrap().push(notify_id.to_string());
        Ok(())
    }

    fn binding(&self) -> Box<dyn DomainBinding> {
        let binding = FakeBinding::default();
        *binding.bound.lock().unwrap() = Some(DOMAIN.to_string());
        Box::new(binding)
    }

    fn sn_challenge(&self) -> Result<Arc<dyn ChallengeWriter>, String> {
        Err("no device".to_string())
    }
}

struct Node {
    _root: tempfile::TempDir,
    dns: Arc<FakeDns>,
    provider: Arc<FakeProvider>,
    certificates: Arc<FakeCertificates>,
    zone: Arc<FakeZone>,
    runtime: DomainRuntime,
    facts: NodeFacts,
}

impl Node {
    fn start_config(&self) -> Value {
        serde_json::from_slice(&std::fs::read(&self.facts.start_config).unwrap()).unwrap()
    }

    fn credentials(&self) -> Vec<String> {
        let mut names = std::fs::read_dir(self.facts.security_root.join("dns_credentials"))
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.file_name().to_string_lossy().to_string())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    fn notices(&self) -> Vec<String> {
        self.zone
            .notices
            .lock()
            .unwrap()
            .values()
            .cloned()
            .collect()
    }

    fn withdrawn(&self) -> Vec<String> {
        self.zone.withdrawn.lock().unwrap().clone()
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        self.runtime
            .call(method, params)
            .await
            .map_err(|error| error.to_string())
    }
}

fn node(hosting: Option<Value>) -> Node {
    let root = tempfile::tempdir().unwrap();
    let facts = NodeFacts {
        hostname: DOMAIN.to_string(),
        net_id: "nat".to_string(),
        public_ips: vec!["192.168.1.2".parse().unwrap()],
        owner_name: "alice".to_string(),
        security_root: root.path().join("security"),
        start_config: root.path().join("security/start_config.json"),
        state_file: root.path().join("local/domain_state.json"),
    };
    std::fs::create_dir_all(&facts.security_root).unwrap();
    std::fs::write(
        &facts.start_config,
        json!({"schema": "x", "domain_hosting": hosting}).to_string(),
    )
    .unwrap();
    let world = world();
    let zone = Arc::new(FakeZone::default());
    *zone.hosting.lock().unwrap() =
        hosting.map(|hosting| serde_json::from_value(hosting).unwrap());
    let service = world.service.with_stored(facts.security_root.clone());
    Node {
        runtime: DomainRuntime::new(facts.clone(), Some(service), zone.clone()),
        _root: root,
        dns: world.dns,
        provider: world.provider,
        certificates: world.certificates,
        zone,
        facts,
    }
}

fn dns_api_node() -> Node {
    let node = node(Some(json!({
        "schema_version": 1, "mode": "dns_api", "certificate": "acme", "domain": DOMAIN,
        "provider": "cloudflare", "credential_id": "old-1",
        "acme_issuer": "https://acme-staging-v02.api.letsencrypt.org/directory"
    })));
    let credential = credential_of(
        "cloudflare".to_string(),
        BTreeMap::from([("api_token".to_string(), TEST_TOKEN.to_string())]),
        None,
    );
    let path = cyfs_dns_provider::credential_path(&node.facts.security_root, "old-1").unwrap();
    cyfs_dns_provider::save_credential(&path, &credential).unwrap();
    for (name, ty, value) in [
        (format!("_pkx.{DOMAIN}"), RecordType::TXT, PKX),
        (DOMAIN.to_string(), RecordType::CNAME, ENTRY),
        (format!("*.{DOMAIN}"), RecordType::CNAME, ENTRY),
    ] {
        node.dns.add("example.com", &name, ty, value);
    }
    node
}

fn cert(host: &str, error: Option<&str>, not_after: u64) -> Value {
    json!({
        "host": host, "loaded": true, "not_after": not_after, "issuer": "x",
        "fingerprint": "y", "manager": "acme",
        "acme": { "state": if error.is_some() { "renewing" } else { "ready" },
                  "last_error": error.map(|message| json!({"message": message, "at": 1})),
                  "next_retry_at": null }
    })
}

#[tokio::test]
async fn a_default_hostname_has_a_status_and_nothing_else() {
    let node = node(None);
    *node.zone.certs.lock().unwrap() =
        vec![cert(DOMAIN, None, 10), cert("other.example", None, 10)];
    let status = node.call("domain.status", json!({})).await.unwrap();
    assert_eq!(status["hosting"], Value::Null);
    assert_eq!(status["hostname"], DOMAIN);
    assert_eq!(status["certificates"].as_array().unwrap().len(), 1);
    assert_eq!(status["credential"], Value::Null);
    assert_eq!(status["check"], Value::Null);
    assert_eq!(status["problems"], json!([]));
    for (method, params) in [
        ("domain.check", json!({})),
        ("domain.providers", json!({})),
        ("domain.inspect_certificate", json!({"files": []})),
        ("domain.plan", json!({"mode": "sn", "certificate": "acme"})),
        (
            "domain.apply",
            json!({"mode": "dns_api", "certificate": "acme", "credential_id": "x", "confirm": []}),
        ),
        (
            "domain.verify",
            json!({"mode": "sn", "certificate": "acme"}),
        ),
        (
            "domain.update",
            json!({"mode": "sn", "certificate": "acme", "accept_warnings": false}),
        ),
    ] {
        let error = node.call(method, params).await.unwrap_err();
        assert!(
            error.contains("[domain:default_hostname]"),
            "{method} {error}"
        );
    }
    assert!(node.call("domain.status", json!({"x": 1})).await.is_err());
    assert!(node.call("domain.unknown", json!({})).await.is_err());
    assert!(node.runtime.round().await.unwrap());
}

#[tokio::test]
async fn the_page_can_check_and_read_the_status() {
    let node = dns_api_node();
    let check = node.call("domain.check", json!({})).await.unwrap();
    assert_eq!(check["ready"], true, "{check:#}");
    let status = node.call("domain.status", json!({})).await.unwrap();
    assert_eq!(status["check"], check);
    assert_eq!(
        status["credential"],
        json!({"id": "old-1", "provider": "cloudflare"})
    );
    assert_eq!(status["net_id"], "nat");
    assert!(!status.to_string().contains(TEST_TOKEN));
    let providers = node.call("domain.providers", json!({})).await.unwrap();
    assert!(!providers["providers"].as_array().unwrap().is_empty());
    let plan = node
        .call(
            "domain.plan",
            json!({"mode": "dns_api", "certificate": "acme"}),
        )
        .await
        .unwrap();
    assert_eq!(plan["records"].as_array().unwrap().len(), 3);
    assert_eq!(plan["conflicts"], json!([]));
}

#[tokio::test]
async fn a_new_token_replaces_the_old_one() {
    let node = dns_api_node();
    let applied = node
        .call(
            "domain.apply",
            json!({"mode": "dns_api", "certificate": "acme", "provider": "cloudflare",
                   "fields": {"api_token": "another-secret-token"}, "confirm": []}),
        )
        .await
        .unwrap();
    let id = applied["credential_id"].as_str().unwrap().to_string();
    let update = json!({"mode": "dns_api", "certificate": "acme",
                        "credential_id": id, "accept_warnings": false});

    node.zone.read_only.store(true, Ordering::Relaxed);
    let error = node
        .call("domain.update", update.clone())
        .await
        .unwrap_err();
    assert!(error.contains("[domain:install_failed]"), "{error}");
    assert_eq!(node.credentials(), vec!["old-1.json"]);
    assert_eq!(
        node.start_config()["domain_hosting"]["credential_id"],
        "old-1"
    );
    node.zone.read_only.store(false, Ordering::Relaxed);

    let status = node.call("domain.update", update).await.unwrap();
    assert_eq!(status["credential"]["id"], id);
    assert_eq!(node.credentials(), vec![format!("{id}.json")]);
    assert_eq!(node.start_config()["domain_hosting"]["credential_id"], id);
    assert_eq!(
        node.start_config()["domain_hosting"]["acme_issuer"],
        "https://acme-staging-v02.api.letsencrypt.org/directory"
    );
    assert!(!node
        .start_config()
        .to_string()
        .contains("another-secret-token"));
}

#[cfg(unix)]
#[tokio::test]
async fn the_start_config_keeps_its_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let node = dns_api_node();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    for expected in [0o600, 0o640] {
        std::fs::set_permissions(
            &node.facts.start_config,
            std::fs::Permissions::from_mode(expected),
        )
        .unwrap();
        let hosting = node.zone.hosting().await.unwrap().unwrap();
        write_start_config_hosting(&node.facts.start_config, &hosting).unwrap();
        assert_eq!(mode(&node.facts.start_config), expected);
    }
    assert_eq!(node.start_config()["schema"], "x");
    assert_eq!(
        write_start_config_hosting(
            &node.facts.security_root.join("none.json"),
            &node.zone.hosting().await.unwrap().unwrap()
        )
        .unwrap(),
        None
    );
}

#[tokio::test]
async fn certificate_sources_are_switched_by_the_node() {
    let node = dns_api_node();
    let mut params =
        json!({"mode": "dns_api", "certificate": "upload", "accept_warnings": false});
    // The issued certificate is no uploaded one.
    node.certificates.put(DOMAIN, CertManager::Acme, u64::MAX);
    node.certificates
        .put(&format!("*.{DOMAIN}"), CertManager::Acme, u64::MAX);
    let error = node
        .call("domain.update", params.clone())
        .await
        .unwrap_err();
    assert!(error.contains("certificate_missing"), "{error}");

    let inspected = node
        .call("domain.inspect_certificate", json!({"files": ["cGVt"]}))
        .await
        .unwrap();
    params["certificate_id"] = inspected["certificate_id"].clone();
    let status = node.call("domain.update", params.clone()).await.unwrap();
    assert_eq!(status["hosting"]["certificate"], "upload");
    assert_eq!(node.certificates.manager(DOMAIN), Some(CertManager::Manual));
    // The token stays: it keeps the records.
    assert_eq!(status["credential"]["id"], "old-1");
    assert_eq!(node.credentials(), vec!["old-1.json"]);

    // Same mode without a new certificate keeps the installed one.
    params.as_object_mut().unwrap().remove("certificate_id");
    node.call("domain.update", params).await.unwrap();

    let status = node
        .call(
            "domain.update",
            json!({"mode": "dns_api", "certificate": "acme", "accept_warnings": false}),
        )
        .await
        .unwrap();
    assert_eq!(status["hosting"]["certificate"], "acme");
    assert_eq!(node.certificates.manager(DOMAIN), Some(CertManager::Acme));
}

async fn new_token(node: &Node, certificate: &str, token: &str) -> String {
    node.call(
        "domain.apply",
        json!({"mode": "dns_api", "certificate": certificate, "provider": "cloudflare",
               "fields": {"api_token": token}, "confirm": []}),
    )
    .await
    .unwrap()["credential_id"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn an_unrelated_finding_does_not_keep_a_dead_token_or_certificate() {
    let node = dns_api_node();
    node.dns.add(
        "example.com",
        &format!("ood1.{DOMAIN}"),
        RecordType::A,
        "192.0.2.1",
    );
    let id = new_token(&node, "acme", "another-secret-token").await;
    let update = json!({"mode": "dns_api", "certificate": "acme",
                        "credential_id": id, "accept_warnings": false});

    node.provider.rejected.store(true, Ordering::Relaxed);
    let error = node
        .call("domain.update", update.clone())
        .await
        .unwrap_err();
    assert!(error.contains("[domain:credential_rejected]"), "{error}");
    assert_eq!(node.credentials(), vec!["old-1.json"]);
    node.provider.rejected.store(false, Ordering::Relaxed);
    tokio::time::sleep(Duration::from_millis(20)).await;

    // A source that changes is still checked in full.
    let inspected = node
        .call("domain.inspect_certificate", json!({"files": ["cGVt"]}))
        .await
        .unwrap();
    let switch = json!({"mode": "dns_api", "certificate": "upload",
                        "certificate_id": inspected["certificate_id"], "accept_warnings": false});
    let error = node
        .call("domain.update", switch.clone())
        .await
        .unwrap_err();
    assert!(error.contains("stale_record"), "{error}");

    let other = new_token(&node, "acme", "a-third-secret-token").await;
    let status = node
        .call(
            "domain.update",
            json!({"mode": "dns_api", "certificate": "acme",
                   "credential_id": other, "accept_warnings": false}),
        )
        .await
        .unwrap();
    assert_eq!(status["credential"]["id"], other);
    assert_eq!(node.credentials(), vec![format!("{other}.json")]);
}

#[tokio::test]
async fn an_uploaded_certificate_is_replaced_whatever_the_records_say() {
    use cyfs_identity_cert::CheckLevel;
    let node = node(Some(
        json!({"schema_version": 1, "mode": "manual", "certificate": "upload", "domain": DOMAIN}),
    ));
    let inspected = node
        .call("domain.inspect_certificate", json!({"files": ["cGVt"]}))
        .await
        .unwrap();
    let mut update = json!({"mode": "manual", "certificate": "upload",
                            "certificate_id": inspected["certificate_id"], "accept_warnings": false});
    *node.certificates.inspection.lock().unwrap() = Some(inspection(DOMAIN, CheckLevel::Warn));
    let error = node
        .call("domain.update", update.clone())
        .await
        .unwrap_err();
    assert!(
        error.contains("[domain:certificate_warning_unconfirmed]"),
        "{error}"
    );
    assert_eq!(node.certificates.manager(DOMAIN), None);
    update["accept_warnings"] = json!(true);
    node.call("domain.update", update).await.unwrap();
    assert_eq!(node.certificates.manager(DOMAIN), Some(CertManager::Manual));
}

#[tokio::test]
async fn a_token_that_only_keeps_records_is_tried_on_the_proof_record() {
    let node = node(Some(json!({
        "schema_version": 1, "mode": "dns_api", "certificate": "upload", "domain": DOMAIN,
        "provider": "cloudflare", "credential_id": "old-1"
    })));
    let id = new_token(&node, "upload", "another-secret-token").await;
    let update = json!({"mode": "dns_api", "certificate": "upload",
                        "credential_id": id, "accept_warnings": false});
    node.provider.rejected.store(true, Ordering::Relaxed);
    let error = node
        .call("domain.update", update.clone())
        .await
        .unwrap_err();
    assert!(error.contains("[domain:credential_rejected]"), "{error}");
    node.provider.rejected.store(false, Ordering::Relaxed);
    let status = node.call("domain.update", update).await.unwrap();
    assert_eq!(status["credential"]["id"], id);
    let challenges = node
        .provider
        .writes
        .lock()
        .unwrap()
        .iter()
        .filter(|write| write.contains("_acme-challenge"))
        .count();
    assert_eq!(challenges, 0);
}

#[tokio::test]
async fn leaving_dns_api_removes_the_token() {
    let node = dns_api_node();
    let inspected = node
        .call("domain.inspect_certificate", json!({"files": ["cGVt"]}))
        .await
        .unwrap();
    let status = node
        .call(
            "domain.update",
            json!({"mode": "manual", "certificate": "upload",
                   "certificate_id": inspected["certificate_id"], "accept_warnings": false}),
        )
        .await
        .unwrap();
    assert_eq!(status["credential"], Value::Null);
    assert!(node.credentials().is_empty());
    assert!(node.start_config()["domain_hosting"]
        .get("credential_id")
        .is_none());
}

#[tokio::test]
async fn an_update_that_is_not_ready_changes_nothing() {
    let node = dns_api_node();
    let verify = node
        .call(
            "domain.verify",
            json!({"mode": "sn", "certificate": "acme"}),
        )
        .await
        .unwrap();
    assert_eq!(verify["ready"], false);
    let error = node
        .call(
            "domain.update",
            json!({"mode": "sn", "certificate": "acme", "accept_warnings": false}),
        )
        .await
        .unwrap_err();
    assert!(error.contains("[domain:domain_not_ready]"), "{error}");
    assert_eq!(node.credentials(), vec!["old-1.json"]);
    assert_eq!(node.start_config()["domain_hosting"]["mode"], "dns_api");
}

#[tokio::test]
async fn missing_records_are_written_again_and_changed_ones_are_not() {
    let node = dns_api_node();
    let wildcard = format!("*.{DOMAIN}");
    node.dns
        .remove("example.com", &wildcard, RecordType::CNAME, None);
    assert!(node.runtime.round().await.unwrap());
    assert_eq!(
        node.dns.values("example.com", &wildcard, RecordType::CNAME),
        vec![ENTRY]
    );

    node.dns
        .remove("example.com", DOMAIN, RecordType::CNAME, None);
    node.dns
        .add("example.com", DOMAIN, RecordType::A, "192.0.2.1");
    assert!(!node.runtime.round().await.unwrap());
    assert_eq!(
        node.dns.values("example.com", DOMAIN, RecordType::A),
        vec!["192.0.2.1"]
    );
    assert!(node
        .dns
        .values("example.com", DOMAIN, RecordType::CNAME)
        .is_empty());
    assert!(node.notices().is_empty());
}

#[tokio::test]
async fn a_revoked_token_is_told_once_per_episode() {
    let node = dns_api_node();
    assert!(node.runtime.round().await.unwrap());
    assert!(node.notices().is_empty());
    node.provider.rejected.store(true, Ordering::Relaxed);
    assert!(!node.runtime.round().await.unwrap());
    assert!(!node.runtime.round().await.unwrap());
    assert_eq!(node.notices().len(), 1);
    assert!(node.notices()[0].contains("token"));
    let status = node.call("domain.status", json!({})).await.unwrap();
    assert_eq!(status["problems"], json!(["credential_rejected"]));

    // A restart continues the episode.
    let saved = std::fs::read_to_string(&node.facts.state_file).unwrap();
    assert!(saved.contains("old-1"));
    let restarted = DomainRuntime::new(node.facts.clone(), None, node.zone.clone());
    assert!(restarted
        .state
        .lock()
        .unwrap()
        .episodes
        .credential_rejected
        .is_some());

    assert!(node.withdrawn().is_empty(), "the token is still refused");
    node.provider.rejected.store(false, Ordering::Relaxed);
    node.zone.withdraw_fails.store(true, Ordering::Relaxed);
    node.runtime.round().await.unwrap();
    let status = node.call("domain.status", json!({})).await.unwrap();
    assert_eq!(status["problems"], json!([]));
    assert!(node.withdrawn().is_empty());

    // The token works again: its notice is withdrawn, once it can be.
    node.zone.withdraw_fails.store(false, Ordering::Relaxed);
    node.runtime.round().await.unwrap();
    node.runtime.round().await.unwrap();
    let withdrawn = node.withdrawn();
    assert_eq!(withdrawn.len(), 1, "{withdrawn:?}");
    assert!(
        withdrawn[0].starts_with("nt:domain-credential-rejected:old-1:"),
        "{withdrawn:?}"
    );
}

#[tokio::test]
async fn a_failing_renewal_is_told_after_a_while_and_again_before_expiry() {
    let node = dns_api_node();
    let now = buckyos_get_unix_timestamp();
    let wildcard = format!("*.{DOMAIN}");
    *node.zone.certs.lock().unwrap() = vec![
        cert(DOMAIN, None, now),
        cert(&wildcard, Some("rate limited"), now + 40 * 86400),
    ];
    assert!(!node.runtime.round().await.unwrap());
    assert!(
        node.notices().is_empty(),
        "the first attempt may just be unlucky"
    );
    let status = node.call("domain.status", json!({})).await.unwrap();
    assert_eq!(status["problems"], json!(["renewal_failed"]));

    let failing_for = |secs: u64| {
        node.runtime.state.lock().unwrap().episodes.renewal_failed = Some(now - secs - 1);
    };
    failing_for(RENEWAL_GRACE_SECS - 60);
    node.runtime.round().await.unwrap();
    assert!(node.notices().is_empty(), "the certificate is still good");

    failing_for(RENEWAL_GRACE_SECS);
    node.runtime.round().await.unwrap();
    node.runtime.round().await.unwrap();
    assert_eq!(node.notices().len(), 1);

    *node.zone.certs.lock().unwrap() =
        vec![cert(&wildcard, Some("rate limited"), now + 13 * 86400)];
    node.runtime.round().await.unwrap();
    node.runtime.round().await.unwrap();
    assert_eq!(node.notices().len(), 2);

    assert!(node.withdrawn().is_empty(), "the renewal still fails");
    *node.zone.certs.lock().unwrap() = vec![cert(&wildcard, None, now + 90 * 86400)];
    assert!(node.runtime.round().await.unwrap());
    assert_eq!(
        node.runtime.state.lock().unwrap().episodes,
        Episodes::default()
    );
    let mut withdrawn = node.withdrawn();
    withdrawn.sort();
    assert_eq!(withdrawn.len(), 2, "{withdrawn:?}");
    assert!(
        withdrawn[0].starts_with(&format!("nt:domain-certificate-expiring:{DOMAIN}:")),
        "{withdrawn:?}"
    );
    assert!(
        withdrawn[1].starts_with(&format!("nt:domain-renewal-failed:{DOMAIN}:")),
        "{withdrawn:?}"
    );
    assert!(node.runtime.round().await.unwrap());
    assert_eq!(node.withdrawn().len(), 2);
}

#[tokio::test]
async fn a_zone_without_a_certificate_for_the_next_day_is_told_of_soon() {
    let now = buckyos_get_unix_timestamp();
    let wildcard = format!("*.{DOMAIN}");
    let valid = cert(&wildcard, Some("x"), now + 40 * 86400);
    let mut missing = cert(DOMAIN, Some("x"), now);
    missing["not_after"] = Value::Null;
    for certs in [
        vec![missing.clone()],
        vec![missing, valid],
        vec![cert(DOMAIN, Some("x"), now + 3600)],
    ] {
        let node = dns_api_node();
        *node.zone.certs.lock().unwrap() = certs;
        let failing_for = |secs: u64| {
            node.runtime.state.lock().unwrap().episodes.renewal_failed = Some(now - secs - 1);
        };
        failing_for(ISSUANCE_GRACE_SECS - 60);
        node.runtime.round().await.unwrap();
        assert!(node.notices().is_empty());
        failing_for(ISSUANCE_GRACE_SECS);
        node.runtime.round().await.unwrap();
        assert!(!node.notices().is_empty());
    }
}

#[tokio::test]
async fn a_certificate_no_longer_ordered_is_told_of_and_can_be_started_again() {
    let node = dns_api_node();
    let now = buckyos_get_unix_timestamp();
    let mut stopped = cert(DOMAIN, Some("no TXT record"), now);
    stopped["not_after"] = Value::Null;
    stopped["acme"]["state"] = json!("stopped");
    *node.zone.certs.lock().unwrap() = vec![stopped, json!({"host": "*.home.example.com"})];
    node.runtime.state.lock().unwrap().episodes.renewal_failed =
        Some(now - ISSUANCE_GRACE_SECS - 1);
    node.runtime.round().await.unwrap();
    node.runtime.round().await.unwrap();
    let notices = node.notices();
    assert!(
        notices.contains(&format!(
            "The certificate of {DOMAIN} is not requested any more"
        )),
        "{notices:?}"
    );

    // Ordered again: only the notice that it is not requested any more is over.
    let mut renewing = cert(DOMAIN, Some("no TXT record"), now);
    renewing["not_after"] = Value::Null;
    let stopped = std::mem::replace(
        &mut *node.zone.certs.lock().unwrap(),
        vec![renewing, json!({"host": "*.home.example.com"})],
    );
    node.runtime.round().await.unwrap();
    let withdrawn = node.withdrawn();
    assert_eq!(withdrawn.len(), 1, "{withdrawn:?}");
    assert!(
        withdrawn[0].starts_with(&format!("nt:domain-certificate-stopped:{DOMAIN}:")),
        "{withdrawn:?}"
    );
    *node.zone.certs.lock().unwrap() = stopped;

    let restart = |host: &str| node.call("domain.restart_certificate", json!({ "host": host }));
    let status = restart(DOMAIN).await.unwrap();
    assert_eq!(status["certificates"][0]["host"], DOMAIN);
    assert_eq!(*node.zone.restarted.lock().unwrap(), [DOMAIN]);
    for host in ["*.home.example.com", "other.example"] {
        let error = restart(host).await.unwrap_err();
        assert!(error.contains("certificate_not_automatic"), "{error}");
    }
    assert_eq!(node.zone.restarted.lock().unwrap().len(), 1);

    node.runtime.restart_stopped_certificates(DOMAIN).await;
    assert_eq!(node.zone.restarted.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn an_offline_node_tells_no_trouble_with_the_domain() {
    let node = dns_api_node();
    let now = buckyos_get_unix_timestamp();
    *node.zone.certs.lock().unwrap() = vec![cert(
        DOMAIN,
        Some("error sending request"),
        now + 10 * 86400,
    )];
    let since = now - RENEWAL_GRACE_SECS - 1;
    node.runtime.state.lock().unwrap().episodes.renewal_failed = Some(since);
    node.dns.offline.store(true, Ordering::Relaxed);
    assert!(!node.runtime.round().await.unwrap());
    assert!(node.notices().is_empty());
    let status = node.call("domain.status", json!({})).await.unwrap();
    assert_eq!(status["problems"], json!([]));
    for item in status["check"]["items"].as_array().unwrap() {
        assert_eq!(
            (&item["status"], &item["code"]),
            (&json!("waiting"), &json!("offline"))
        );
    }

    node.dns.offline.store(false, Ordering::Relaxed);
    node.runtime.round().await.unwrap();
    assert_eq!(node.notices().len(), 2);
    let status = node.call("domain.status", json!({})).await.unwrap();
    assert_eq!(status["problems"], json!(["renewal_failed"]));
}

fn ordering(host: &str, state: &str, next_retry_at: Option<u64>) -> Value {
    let mut status = cert(host, None, 10);
    status["acme"]["state"] = json!(state);
    status["acme"]["next_retry_at"] = json!(next_retry_at);
    status
}

#[test]
fn an_order_is_under_way_while_it_runs_and_not_between_attempts() {
    let now = 1000;
    let busy = |status: Value| order_under_way(DOMAIN, &[status], now);
    for state in ["ordering", "renewing"] {
        assert!(busy(ordering(DOMAIN, state, None)), "{state}");
        assert!(busy(ordering(&format!("*.{DOMAIN}"), state, Some(now - 5))));
        assert!(busy(ordering(DOMAIN, state, Some(now + 30))));
        assert!(!busy(ordering(DOMAIN, state, Some(now + 31))));
        assert!(!busy(ordering("other.example", state, None)));
    }
    for state in ["none", "ready", "manual"] {
        assert!(!busy(ordering(DOMAIN, state, None)), "{state}");
    }
}

#[tokio::test]
async fn no_test_record_is_written_beside_a_real_order() {
    let node = dns_api_node();
    *node.zone.certs.lock().unwrap() = vec![ordering(DOMAIN, "renewing", None)];
    let check = node.call("domain.check", json!({})).await.unwrap();
    let challenge = check["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == "challenge")
        .unwrap();
    assert_eq!(
        (&challenge["status"], &challenge["code"]),
        (&json!("waiting"), &json!("challenge_busy"))
    );
    assert!(!node.runtime.round().await.unwrap());
    assert!(node.provider.writes.lock().unwrap().is_empty());

    // A new token does not wait for it.
    let id = new_token(&node, "acme", "another-secret-token").await;
    let update = json!({"mode": "dns_api", "certificate": "acme",
                        "credential_id": id, "accept_warnings": false});
    let status = node.call("domain.update", update).await.unwrap();
    assert_eq!(status["credential"]["id"], id);

    *node.zone.certs.lock().unwrap() = vec![];
    let check = node.call("domain.check", json!({})).await.unwrap();
    assert_eq!(check["ready"], true, "{check:#}");
    // A trial that passed a moment ago still counts.
    *node.zone.certs.lock().unwrap() = vec![ordering(DOMAIN, "ordering", None)];
    let check = node.call("domain.check", json!({})).await.unwrap();
    assert_eq!(check["ready"], true, "{check:#}");
}

#[tokio::test]
async fn the_periodic_check_writes_no_test_record() {
    let node = dns_api_node();
    for status in [vec![], vec![cert(DOMAIN, None, u64::MAX)]] {
        *node.zone.certs.lock().unwrap() = status;
        assert!(node.runtime.round().await.unwrap());
    }
    *node.zone.certs.lock().unwrap() = vec![cert(DOMAIN, Some("rate limited"), u64::MAX)];
    assert!(!node.runtime.round().await.unwrap());
    let status = node.call("domain.status", json!({})).await.unwrap();
    let challenge = status["check"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == "challenge")
        .unwrap()
        .clone();
    assert_eq!(
        (&challenge["status"], &challenge["code"]),
        (&json!("fail"), &json!("renewal_failed"))
    );
    let writes = node.provider.writes.lock().unwrap().clone();
    assert!(
        writes
            .iter()
            .all(|write| !write.contains("_acme-challenge")),
        "{writes:?}"
    );
}

#[tokio::test]
async fn an_uploaded_certificate_is_never_told_about() {
    let node = node(Some(
        json!({"schema_version": 1, "mode": "manual", "certificate": "upload", "domain": DOMAIN}),
    ));
    let mut status = cert(DOMAIN, Some("x"), 1);
    status["acme"]["state"] = json!("manual");
    *node.zone.certs.lock().unwrap() = vec![status];
    node.runtime.state.lock().unwrap().episodes.renewal_failed = Some(1);
    node.runtime.round().await.unwrap();
    assert!(node.notices().is_empty());
    let status = node.call("domain.status", json!({})).await.unwrap();
    assert_eq!(status["problems"], json!([]));
}

#[tokio::test]
async fn only_a_local_authorized_caller_is_served() {
    let node = node(None);
    let call = |method: &str, token: Option<&str>, ip: &str| {
        let mut request = RPCRequest::new(method, json!({}));
        request.token = token.map(str::to_string);
        node.runtime.handle_rpc_call(request, ip.parse().unwrap())
    };
    assert!(call("domain.status", Some("t"), "127.0.0.1").await.is_ok());
    assert!(call("domain.status", Some("t"), "::ffff:127.0.0.1")
        .await
        .is_ok());
    assert!(call("domain.status", None, "127.0.0.1").await.is_err());
    assert!(call("domain.status", Some("t"), "192.168.1.9")
        .await
        .is_err());
    let _ = call("domain.check", Some("t"), "127.0.0.1").await;
    let _ = call("domain.providers", Some("t"), "127.0.0.1").await;
    assert_eq!(
        *node.zone.authorized.lock().unwrap(),
        vec![false, false, false, true, false]
    );
    for method in [
        "check",
        "inspect_certificate",
        "plan",
        "apply",
        "verify",
        "update",
    ] {
        assert!(needs_sudo(&format!("domain.{method}")), "{method}");
    }
}

fn session(user: &str, target: &str, sudo: bool) -> RPCSessionToken {
    let mut token = RPCSessionToken {
        token_type: ::kRPC::RPCSessionTokenType::Normal,
        token: None,
        aud: None,
        exp: Some(u64::MAX),
        iss: Some("verify-hub".to_string()),
        jti: None,
        sub: Some(user.to_string()),
        appid: Some(target.to_string()),
        sudo,
        extra: HashMap::new(),
    };
    token
        .extra
        .insert(TOKEN_USE_CLAIM.to_string(), json!("session"));
    token
        .extra
        .insert(TOKEN_TARGET_KIND_CLAIM.to_string(), json!("system"));
    bind_token_principal_kind(&mut token, TokenPrincipalKind::User);
    token
}

#[test]
fn the_caller_is_the_owner_on_the_control_panel_with_sudo() {
    SystemServiceId::parse(CONTROL_PANEL_SERVICE_UNIQUE_ID).unwrap();
    let owner = session("alice", CONTROL_PANEL_SERVICE_UNIQUE_ID, true);
    check_caller(&owner, "alice", true).unwrap();
    let reader = session("alice", CONTROL_PANEL_SERVICE_UNIQUE_ID, false);
    check_caller(&reader, "alice", false).unwrap();
    assert!(check_caller(&reader, "alice", true).is_err());
    let other = session("bob", CONTROL_PANEL_SERVICE_UNIQUE_ID, true);
    assert!(check_caller(&other, "alice", false).is_err());
    let elsewhere = session("alice", "nfs-server", true);
    assert!(check_caller(&elsewhere, "alice", false).is_err());
    let mut device = owner.clone();
    bind_token_principal_kind(&mut device, TokenPrincipalKind::Device);
    assert!(check_caller(&device, "alice", false).is_err());
    let mut refresh = owner.clone();
    refresh.sudo = false;
    refresh
        .extra
        .insert(TOKEN_USE_CLAIM.to_string(), json!("refresh"));
    assert!(check_caller(&refresh, "alice", false).is_err());
    let mut foreign = owner;
    foreign.iss = Some("ood1".to_string());
    assert!(check_caller(&foreign, "alice", false).is_err());
}
