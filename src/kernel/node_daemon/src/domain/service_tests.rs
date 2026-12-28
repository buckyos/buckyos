use super::super::check::{CheckTarget, ItemStatus};
use super::super::testing::*;
use super::*;
use ::kRPC::RPCErrors;
use cyfs_identity_cert::CheckLevel;
use std::sync::atomic::Ordering;

const DOMAIN: &str = "home.example.com";

fn setup(mode: DomainHostingMode, net_id: NetId, ips: &[&str]) -> DomainSetup {
    DomainSetup {
        domain: DOMAIN.to_string(),
        mode,
        certificate: if mode == DomainHostingMode::Manual {
            DomainCertificateSource::Upload
        } else {
            DomainCertificateSource::Acme
        },
        net_id,
        public_ips: ips.iter().map(|ip| ip.parse().unwrap()).collect(),
        owner_name: "alice".to_string(),
    }
}

fn token() -> ApplyCredential {
    ApplyCredential::New(credential_of(
        "cloudflare".to_string(),
        BTreeMap::from([("api_token".to_string(), TEST_TOKEN.to_string())]),
        None,
    ))
}

fn write_plan(world: &World, setup: &DomainSetup) {
    for record in record_plan(setup, &world.service.names, PKX) {
        for value in record.values {
            world
                .dns
                .add("example.com", &record.name, record.ty, &value);
        }
    }
}

async fn check(
    world: &World,
    setup: &DomainSetup,
    binding: Option<&FakeBinding>,
    credential_id: Option<&str>,
    certificate_id: Option<&str>,
) -> CheckReport {
    world
        .service
        .check(
            setup,
            binding.map(|binding| binding as &dyn DomainBinding),
            credential_id,
            certificate_id,
            Trial::Run(Duration::from_secs(5)),
        )
        .await
        .unwrap()
}

fn state(report: &CheckReport, id: &str) -> (ItemStatus, Option<String>) {
    let item = report.item(id).unwrap_or_else(|| panic!("no {id}"));
    (item.status, item.code.clone())
}

fn target<'a>(report: &'a CheckReport, label: &str) -> &'a CheckTarget {
    report
        .item("entry")
        .unwrap()
        .targets
        .iter()
        .find(|target| target.host == format!("{label}{DOMAIN}"))
        .unwrap()
}

const PASS: (ItemStatus, Option<String>) = (ItemStatus::Pass, None);

fn fails(code: &str) -> (ItemStatus, Option<String>) {
    (ItemStatus::Fail, Some(code.to_string()))
}

fn waits(code: &str) -> (ItemStatus, Option<String>) {
    (ItemStatus::Waiting, Some(code.to_string()))
}

async fn certificate_id(world: &World) -> String {
    world
        .service
        .inspect_certificate(DOMAIN, &[STANDARD.encode("pem")], None)
        .await
        .unwrap()
        .certificate_id
        .unwrap()
}

#[tokio::test]
async fn ownership_is_bound_only_after_the_authoritative_servers_show_it() {
    let world = world();
    let setup = setup(DomainHostingMode::Manual, NetId::Nat, &[]);
    let binding = FakeBinding::default();
    let report = check(&world, &setup, Some(&binding), None, None).await;
    assert_eq!(state(&report, "ownership"), waits("txt_missing"));
    assert_eq!(
        report.item("ownership").unwrap().expected,
        vec![format!("TXT {PKX}")]
    );
    assert_eq!(report.bound, Some(false));
    assert_eq!(binding.binds.load(Ordering::Relaxed), 0);

    let pkx = format!("_pkx.{DOMAIN}");
    world
        .dns
        .add("example.com", &pkx, RecordType::TXT, "PKX(other)");
    let report = check(&world, &setup, Some(&binding), None, None).await;
    assert_eq!(state(&report, "ownership"), fails("txt_mismatch"));
    assert_eq!(
        report.item("ownership").unwrap().actual,
        vec!["TXT PKX(other)"]
    );

    world.dns.add("example.com", &pkx, RecordType::TXT, PKX);
    let report = check(&world, &setup, None, None, None).await;
    assert_eq!(state(&report, "ownership"), fails("no_session"));

    *binding.bind_error.lock().unwrap() = Some(RPCErrors::ParseRequestError(
        "[SN:1016:domain_proof_failed] {}".to_string(),
    ));
    let report = check(&world, &setup, Some(&binding), None, None).await;
    assert_eq!(
        state(&report, "ownership"),
        waits("bind_domain_proof_failed")
    );
    *binding.bind_error.lock().unwrap() = Some(RPCErrors::ParseRequestError(
        "[SN:1015:invalid_domain] x".to_string(),
    ));
    let report = check(&world, &setup, Some(&binding), None, None).await;
    assert_eq!(state(&report, "ownership"), fails("bind_invalid_domain"));
    *binding.bind_error.lock().unwrap() = Some(RPCErrors::TokenExpired("x".to_string()));
    let report = check(&world, &setup, Some(&binding), None, None).await;
    assert_eq!(state(&report, "ownership"), fails("no_session"));

    let report = check(&world, &setup, Some(&binding), None, None).await;
    assert_eq!(state(&report, "ownership"), PASS);
    assert_eq!(report.bound, Some(true));
    let binds = binding.binds.load(Ordering::Relaxed);
    world.dns.remove("example.com", &pkx, RecordType::TXT, None);
    let report = check(&world, &setup, Some(&binding), None, None).await;
    assert_eq!(state(&report, "ownership"), PASS);
    assert_eq!(binding.binds.load(Ordering::Relaxed), binds);
}

#[tokio::test]
async fn sn_hosting_waits_for_the_delegation() {
    let world = world();
    let setup = setup(DomainHostingMode::Sn, NetId::Nat, &[]);
    let binding = FakeBinding::default();
    world.dns.add(
        "example.com",
        &format!("_pkx.{DOMAIN}"),
        RecordType::TXT,
        PKX,
    );
    let report = check(&world, &setup, Some(&binding), None, None).await;
    assert_eq!(state(&report, "ownership"), PASS);
    assert_eq!(state(&report, "delegation"), waits("ns_missing"));
    assert_eq!(state(&report, "entry"), waits("ns_missing"));
    assert_eq!(
        state(&report, "challenge"),
        (ItemStatus::Skipped, Some("commit_time".to_string()))
    );
    assert_eq!(state(&report, "caa"), PASS);
    assert!(report.item("certificate").is_none());
    assert!(!report.ready);

    world
        .dns
        .delegate("example.com", DOMAIN, &[SN_NS, "ns9.dnshost.net"]);
    let report = check(&world, &setup, Some(&binding), None, None).await;
    assert_eq!(state(&report, "delegation"), fails("ns_extra"));

    world.dns.delegate("example.com", DOMAIN, &[SN_NS]);
    let report = check(&world, &setup, Some(&binding), None, None).await;
    assert_eq!(state(&report, "delegation"), waits("ns_not_answering"));

    world.dns.sn_serves(DOMAIN, RELAY_IP);
    let report = check(&world, &setup, Some(&binding), None, None).await;
    assert!(report.ready, "{report:#?}");
    assert_eq!(report.item("entry").unwrap().targets.len(), 5);

    // Re-activation: the delegation hides `_pkx`, the SN still knows the domain.
    let report = check(&world, &setup, Some(&FakeBinding::default()), None, None).await;
    assert_eq!(state(&report, "ownership"), waits("txt_missing"));
    assert_eq!(
        report.item("ownership").unwrap().detail.as_deref(),
        Some("delegated_to_sn")
    );

    world
        .dns
        .add("buckyos.ai", "other", RecordType::A, "1.1.1.1");
    world.dns.add(
        DOMAIN,
        &format!("ood1.{DOMAIN}"),
        RecordType::A,
        "192.0.2.1",
    );
    let report = check(&world, &setup, Some(&binding), None, None).await;
    assert_eq!(state(&report, "entry"), fails("stale_record"));
}

#[tokio::test]
async fn manual_records_are_checked_one_by_one() {
    let world = world();
    let setup = setup(DomainHostingMode::Manual, NetId::Nat, &[]);
    let binding = FakeBinding::default();
    let certificate = certificate_id(&world).await;
    write_plan(&world, &setup);
    let report = check(&world, &setup, Some(&binding), None, Some(&certificate)).await;
    assert!(report.ready, "{report:#?}");
    assert_eq!(
        report.items.iter().map(|item| item.id).collect::<Vec<_>>(),
        vec!["ownership", "entry", "certificate"]
    );
    assert_eq!(
        target(&report, "ood1.").actual,
        vec![format!("CNAME {ENTRY}")]
    );

    // A public resolver that still has the old answer.
    world
        .dns
        .cache_publicly(DOMAIN, RecordType::A, &["192.0.2.1"]);
    let report = check(&world, &setup, Some(&binding), None, Some(&certificate)).await;
    assert_eq!(state(&report, "entry"), waits("record_mismatch"));
    world.dns.forget_public_cache();

    // Forgotten records of an older setup shadow the wildcard.
    world.dns.add(
        "example.com",
        &format!("ood1.{DOMAIN}"),
        RecordType::A,
        "192.0.2.1",
    );
    let report = check(&world, &setup, Some(&binding), None, Some(&certificate)).await;
    assert_eq!(state(&report, "entry"), fails("stale_record"));
    assert_eq!(target(&report, "ood1.").actual, vec!["A 192.0.2.1"]);
    assert_eq!(target(&report, "sys.").status, ItemStatus::Pass);
    world.dns.remove(
        "example.com",
        &format!("ood1.{DOMAIN}"),
        RecordType::A,
        None,
    );
    world.dns.add(
        "example.com",
        &format!("public.{DOMAIN}"),
        RecordType::TXT,
        "x",
    );
    let report = check(&world, &setup, Some(&binding), None, Some(&certificate)).await;
    assert_eq!(
        target(&report, "public.").code.as_deref(),
        Some("stale_record")
    );
    world.dns.remove(
        "example.com",
        &format!("public.{DOMAIN}"),
        RecordType::TXT,
        None,
    );

    world.dns.remove(
        "example.com",
        &format!("*.{DOMAIN}"),
        RecordType::CNAME,
        None,
    );
    let report = check(&world, &setup, Some(&binding), None, Some(&certificate)).await;
    assert_eq!(state(&report, "entry"), waits("record_missing"));
    assert_eq!(target(&report, "").status, ItemStatus::Pass);

    world
        .dns
        .remove("example.com", DOMAIN, RecordType::CNAME, None);
    world
        .dns
        .add("example.com", DOMAIN, RecordType::A, "192.0.2.1");
    let report = check(&world, &setup, Some(&binding), None, Some(&certificate)).await;
    assert_eq!(state(&report, "entry"), fails("record_conflict"));
    world.dns.remove("example.com", DOMAIN, RecordType::A, None);
    world.dns.add(
        "example.com",
        DOMAIN,
        RecordType::CNAME,
        "other.example.net",
    );
    let report = check(&world, &setup, Some(&binding), None, Some(&certificate)).await;
    assert_eq!(state(&report, "entry"), fails("record_mismatch"));

    let report = check(&world, &setup, Some(&binding), None, None).await;
    assert_eq!(state(&report, "certificate"), fails("certificate_missing"));
    let report = check(&world, &setup, Some(&binding), None, Some("unknown")).await;
    assert_eq!(state(&report, "certificate"), fails("certificate_missing"));
}

#[tokio::test]
async fn a_lagging_name_server_keeps_it_waiting() {
    let world = world();
    let setup = setup(DomainHostingMode::Manual, NetId::Wan, &["203.0.113.7"]);
    write_plan(&world, &setup);
    let binding = FakeBinding::default();
    let certificate = certificate_id(&world).await;
    let report = check(&world, &setup, Some(&binding), None, Some(&certificate)).await;
    assert!(report.ready, "{report:#?}");
    world
        .dns
        .add("example.com", DOMAIN, RecordType::AAAA, "2001:db8::9");
    let report = check(&world, &setup, Some(&binding), None, Some(&certificate)).await;
    assert_eq!(state(&report, "entry"), fails("record_mismatch"));
    world
        .dns
        .remove("example.com", DOMAIN, RecordType::AAAA, None);
    world.dns.kill_server("ns2.dnshost.net");
    let report = check(&world, &setup, Some(&binding), None, Some(&certificate)).await;
    assert!(report.ready, "one reachable server is enough: {report:#?}");
    world.dns.kill_server("ns1.dnshost.net");
    world.dns.kill_server("a.gtld-servers.net");
    let report = check(&world, &setup, Some(&binding), None, Some(&certificate)).await;
    assert!(!report.ready);
    assert!(report
        .items
        .iter()
        .filter(|item| item.id != "certificate")
        .all(|item| item.code.as_deref() == Some("lookup_failed")));
    assert!(!report.is_offline(), "only these servers are unreachable");
}

#[tokio::test]
async fn an_offline_node_says_so_and_judges_nothing() {
    let world = world();
    let setup = setup(DomainHostingMode::Manual, NetId::Wan, &["203.0.113.7"]);
    let binding = FakeBinding::default();
    world.dns.offline.store(true, Ordering::Relaxed);
    let report = check(&world, &setup, Some(&binding), None, None).await;
    assert!(report.is_offline());
    assert!(!report.ready);
    assert!(report
        .items
        .iter()
        .all(|item| state(&report, item.id)
            == (ItemStatus::Waiting, Some("offline".to_string()))));
}

#[tokio::test]
async fn a_proxied_cloudflare_record_is_refused() {
    let world = world();
    let cloudflare = ["amy.ns.cloudflare.com", "bob.ns.cloudflare.com"];
    world.dns.zone("example.com", &cloudflare);
    world.dns.delegate("com", "example.com", &cloudflare);
    let setup = setup(DomainHostingMode::Manual, NetId::Nat, &[]);
    let binding = FakeBinding::default();
    let certificate = certificate_id(&world).await;
    write_plan(&world, &setup);
    world
        .dns
        .remove("example.com", DOMAIN, RecordType::CNAME, None);
    world
        .dns
        .add("example.com", DOMAIN, RecordType::A, "104.16.1.2");
    let report = check(&world, &setup, Some(&binding), None, Some(&certificate)).await;
    assert_eq!(state(&report, "entry"), fails("proxied"));

    // The same for fixed addresses.
    let wan = super::DomainSetup {
        net_id: NetId::Wan,
        public_ips: vec!["203.0.113.7".parse().unwrap()],
        ..setup.clone()
    };
    let report = check(&world, &wan, Some(&binding), None, Some(&certificate)).await;
    assert_eq!(target(&report, "").code.as_deref(), Some("proxied"));
}

#[tokio::test]
async fn a_flattened_apex_cname_is_compared_by_address() {
    let world = world();
    let cloudflare = ["amy.ns.cloudflare.com", "bob.ns.cloudflare.com"];
    world.dns.zone("example.com", &cloudflare);
    world.dns.delegate("com", "example.com", &cloudflare);
    let mut setup = setup(DomainHostingMode::Manual, NetId::Nat, &[]);
    setup.domain = "example.com".to_string();
    let binding = FakeBinding::default();
    world
        .dns
        .add("example.com", "_pkx.example.com", RecordType::TXT, PKX);
    world
        .dns
        .add("example.com", "example.com", RecordType::A, RELAY_IP);
    world
        .dns
        .add("example.com", "*.example.com", RecordType::CNAME, ENTRY);
    let report = check(&world, &setup, Some(&binding), None, None).await;
    assert_eq!(state(&report, "entry"), PASS, "{report:#?}");
    assert!(world
        .service
        .plan(&setup)
        .await
        .unwrap()
        .conflicts
        .is_empty());
    world
        .dns
        .remove("example.com", "example.com", RecordType::A, None);
    world
        .dns
        .add("example.com", "example.com", RecordType::A, "104.16.1.2");
    let report = check(&world, &setup, Some(&binding), None, None).await;
    assert_eq!(state(&report, "entry"), fails("proxied"));
}

#[tokio::test]
async fn an_apex_needs_a_subdomain_where_it_cannot_hold_a_cname() {
    let world = world();
    let mut setup = setup(DomainHostingMode::Manual, NetId::Nat, &[]);
    setup.domain = "example.com".to_string();
    let report = check(&world, &setup, None, None, None).await;
    assert_eq!(state(&report, "entry"), fails("apex_needs_subdomain"));
    setup.mode = DomainHostingMode::Sn;
    setup.certificate = DomainCertificateSource::Acme;
    let report = check(&world, &setup, None, None, None).await;
    assert_eq!(state(&report, "delegation"), fails("apex_needs_subdomain"));
    assert!(!report.ready);
    setup.mode = DomainHostingMode::DnsApi;
    let error = world.service.apply(&setup, token(), &[]).await.unwrap_err();
    assert_eq!(error.code, "apex_needs_subdomain");
}

#[tokio::test]
async fn caa_matters_only_for_automatic_certificates() {
    let world = world();
    world.dns.add(
        "example.com",
        "example.com",
        RecordType::CAA,
        "0 issue \"digicert.com\"",
    );
    let mut setup = setup(DomainHostingMode::Sn, NetId::Nat, &[]);
    let report = check(&world, &setup, None, None, None).await;
    assert_eq!(state(&report, "caa"), fails("caa_denied"));
    setup.certificate = DomainCertificateSource::Upload;
    let report = check(&world, &setup, None, None, None).await;
    assert!(report.item("caa").is_none());
}

#[tokio::test]
async fn records_are_written_once_and_only_the_planned_ones() {
    let world = world();
    let setup = setup(DomainHostingMode::DnsApi, NetId::Nat, &[]);
    world
        .dns
        .add("example.com", "example.com", RecordType::TXT, "v=spf1");
    world.dns.add(
        "example.com",
        &format!("ood1.{DOMAIN}"),
        RecordType::A,
        "192.0.2.1",
    );
    let first = world.service.apply(&setup, token(), &[]).await.unwrap();
    let id = first.credential_id.clone().unwrap();
    assert!(id.starts_with("home-example-com-"), "{id}");
    assert!(id.len() <= 64 && !id.contains(TEST_TOKEN));
    assert!(first
        .results
        .iter()
        .all(|r| r.status == ApplyStatus::Written));
    assert!(first.conflicts.is_empty());
    assert_eq!(
        world.dns.values("example.com", DOMAIN, RecordType::CNAME),
        vec![ENTRY]
    );

    let again = world.service.apply(&setup, token(), &[]).await.unwrap();
    assert_eq!(again.credential_id.as_deref(), Some(id.as_str()));
    let by_id = world
        .service
        .apply(&setup, ApplyCredential::Known(id.clone()), &[])
        .await
        .unwrap();
    for response in [again, by_id] {
        assert!(response
            .results
            .iter()
            .all(|r| r.status == ApplyStatus::Unchanged));
    }
    let pkx = format!("_pkx.{DOMAIN}");
    assert_eq!(
        world.dns.values("example.com", &pkx, RecordType::TXT),
        vec![PKX]
    );
    assert_eq!(
        world
            .dns
            .values("example.com", "example.com", RecordType::TXT),
        vec!["v=spf1"]
    );
    let touched = world.provider.writes.lock().unwrap().clone();
    assert!(
        touched
            .iter()
            .all(|write| write.contains(DOMAIN) && !write.contains("ood1")),
        "{touched:?}"
    );
    assert!(world
        .service
        .apply(&setup, ApplyCredential::Known("unknown".to_string()), &[])
        .await
        .is_err_and(|error| error.code == "credential_missing"));
}

#[tokio::test]
async fn a_half_written_plan_is_completed_by_a_retry() {
    let world = world();
    let setup = setup(DomainHostingMode::DnsApi, NetId::Nat, &[]);
    world
        .dns
        .add("example.com", DOMAIN, RecordType::CNAME, ENTRY);
    let response = world.service.apply(&setup, token(), &[]).await.unwrap();
    assert_eq!(
        response
            .results
            .iter()
            .map(|r| r.status)
            .collect::<Vec<_>>(),
        vec![
            ApplyStatus::Written,
            ApplyStatus::Unchanged,
            ApplyStatus::Written
        ]
    );
    assert_eq!(
        world.dns.values("example.com", DOMAIN, RecordType::CNAME),
        vec![ENTRY]
    );
}

#[tokio::test]
async fn conflicts_are_changed_only_when_confirmed() {
    let world = world();
    let setup = setup(DomainHostingMode::DnsApi, NetId::Nat, &[]);
    world
        .dns
        .add("example.com", DOMAIN, RecordType::A, "192.0.2.1");
    world.dns.add(
        "example.com",
        &format!("_pkx.{DOMAIN}"),
        RecordType::TXT,
        "other",
    );
    let plan = world.service.plan(&setup).await.unwrap();
    assert_eq!(plan.records.len(), 3);
    assert_eq!(plan.conflicts.len(), 1);

    let response = world.service.apply(&setup, token(), &[]).await.unwrap();
    assert_eq!(response.results[1].status, ApplyStatus::NeedsConfirm);
    assert_eq!(response.results[2].status, ApplyStatus::Written);
    assert_eq!(response.conflicts.len(), 1);
    assert_eq!(
        world.dns.values("example.com", DOMAIN, RecordType::A),
        vec!["192.0.2.1"]
    );

    let response = world
        .service
        .apply(&setup, token(), &[DOMAIN.to_string()])
        .await
        .unwrap();
    assert_eq!(response.results[1].status, ApplyStatus::Written);
    assert!(response.conflicts.is_empty());
    assert!(world
        .dns
        .values("example.com", DOMAIN, RecordType::A)
        .is_empty());
    assert_eq!(
        world.dns.values("example.com", DOMAIN, RecordType::CNAME),
        vec![ENTRY]
    );
    assert_eq!(
        world
            .dns
            .values("example.com", &format!("_pkx.{DOMAIN}"), RecordType::TXT),
        vec!["other", PKX]
    );
}

#[tokio::test]
async fn a_refused_token_is_not_kept_and_never_quoted() {
    let world = world();
    let setup = setup(DomainHostingMode::DnsApi, NetId::Nat, &[]);
    world.provider.rejected.store(true, Ordering::Relaxed);
    let response = world.service.apply(&setup, token(), &[]).await.unwrap();
    assert_eq!(response.credential_id, None);
    assert_eq!(response.results.len(), 3);
    assert!(response
        .results
        .iter()
        .all(|r| r.code.as_deref() == Some("credential_rejected")));
    world.provider.rejected.store(false, Ordering::Relaxed);

    let empty = ApplyCredential::New(credential_of(
        "cloudflare".to_string(),
        BTreeMap::new(),
        None,
    ));
    let response = world.service.apply(&setup, empty, &[]).await.unwrap();
    assert_eq!(
        response.results[0].code.as_deref(),
        Some("credential_invalid")
    );

    world.provider.broken.store(true, Ordering::Relaxed);
    let response = world.service.apply(&setup, token(), &[]).await.unwrap();
    assert_eq!(response.credential_id, None);
    assert_eq!(response.results[0].code.as_deref(), Some("provider_error"));

    let credential = credential_of(
        "cloudflare".to_string(),
        BTreeMap::from([("api_token".to_string(), TEST_TOKEN.to_string())]),
        None,
    );
    assert_eq!(
        redact(&format!("GET /x?key={TEST_TOKEN}"), &credential),
        "GET /x?key=***"
    );
    let debug = format!("{credential:?}");
    assert!(!debug.contains(TEST_TOKEN), "{debug}");
}

#[tokio::test]
async fn the_trial_challenge_is_written_seen_and_removed() {
    let world = world();
    let setup = setup(DomainHostingMode::DnsApi, NetId::Nat, &[]);
    let binding = FakeBinding::default();
    let id = world
        .service
        .apply(&setup, token(), &[])
        .await
        .unwrap()
        .credential_id
        .unwrap();
    let report = check(&world, &setup, Some(&binding), Some(&id), None).await;
    assert!(report.ready, "{report:#?}");
    let challenge = format!("_acme-challenge.{DOMAIN}");
    assert!(world
        .dns
        .values("example.com", &challenge, RecordType::TXT)
        .is_empty());

    // A pass is good for a while; another setup starts over.
    let calls = world.provider.calls.load(Ordering::Relaxed);
    check(&world, &setup, Some(&binding), Some(&id), None).await;
    assert_eq!(world.provider.calls.load(Ordering::Relaxed), calls);
    let mut other = setup.clone();
    other.net_id = NetId::Portmap;
    check(&world, &other, Some(&binding), Some(&id), None).await;
    assert!(world.provider.calls.load(Ordering::Relaxed) > calls);

    let report = check(&world, &setup, Some(&binding), None, None).await;
    assert_eq!(state(&report, "challenge"), fails("credential_missing"));
    let report = check(&world, &setup, Some(&binding), Some("unknown"), None).await;
    assert_eq!(state(&report, "challenge"), fails("credential_missing"));
}

#[tokio::test]
async fn a_failing_trial_also_cleans_up() {
    for public_only in [false, true] {
        let world = world();
        let setup = setup(DomainHostingMode::DnsApi, NetId::Nat, &[]);
        let binding = FakeBinding::default();
        let id = world
            .service
            .apply(&setup, token(), &[])
            .await
            .unwrap()
            .credential_id
            .unwrap();
        let challenge = format!("_acme-challenge.{DOMAIN}");
        if public_only {
            world
                .dns
                .cache_publicly(&challenge, RecordType::TXT, &["old"]);
        } else {
            world.provider.lost.store(true, Ordering::Relaxed);
        }
        let report = check(&world, &setup, Some(&binding), Some(&id), None).await;
        assert_eq!(state(&report, "challenge"), waits("challenge_not_visible"));
        assert!(!report.ready);
        assert!(world
            .dns
            .values("example.com", &challenge, RecordType::TXT)
            .is_empty());
        let writes = world.provider.writes.lock().unwrap().clone();
        let count = |what: &str| writes.iter().filter(|w| w.starts_with(what)).count();
        assert_eq!(count(&format!("add {challenge}")), 1);
        assert_eq!(count(&format!("remove {challenge}")), 1);
    }
}

#[tokio::test]
async fn a_running_trial_is_joined_and_survives_a_dropped_caller() {
    let world = world();
    let setup = setup(DomainHostingMode::DnsApi, NetId::Nat, &[]);
    let binding = FakeBinding::default();
    let id = world
        .service
        .apply(&setup, token(), &[])
        .await
        .unwrap()
        .credential_id
        .unwrap();
    world.provider.lost.store(true, Ordering::Relaxed);
    let challenge = format!("_acme-challenge.{DOMAIN}");
    for _ in 0..3 {
        let report = world
            .service
            .check(
                &setup,
                Some(&binding),
                Some(&id),
                None,
                Trial::Run(Duration::from_millis(1)),
            )
            .await
            .unwrap();
        assert_eq!(state(&report, "challenge"), waits("challenge_not_visible"));
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let writes = world.provider.writes.lock().unwrap().clone();
    assert_eq!(
        writes
            .iter()
            .filter(|w| **w == format!("add {challenge} TXT"))
            .count(),
        1
    );
    assert_eq!(
        writes
            .iter()
            .filter(|w| **w == format!("remove {challenge} TXT"))
            .count(),
        1
    );
}

#[tokio::test]
async fn a_token_revoked_after_writing_is_reported_by_the_trial() {
    let world = world();
    let setup = setup(DomainHostingMode::DnsApi, NetId::Nat, &[]);
    let id = world
        .service
        .apply(&setup, token(), &[])
        .await
        .unwrap()
        .credential_id
        .unwrap();
    world.provider.rejected.store(true, Ordering::Relaxed);
    let report = check(
        &world,
        &setup,
        Some(&FakeBinding::default()),
        Some(&id),
        None,
    )
    .await;
    assert_eq!(state(&report, "challenge"), fails("credential_rejected"));
}

struct SnWriter {
    dns: Arc<FakeDns>,
    refused: bool,
    removed: std::sync::atomic::AtomicUsize,
}

#[async_trait]
impl ChallengeWriter for SnWriter {
    async fn add(&self, name: &str, value: &str) -> Result<(), ChallengeFailure> {
        if self.refused {
            return Err(ChallengeFailure {
                code: "challenge_write_failed",
                detail: "[SN:1013:device_permission_denied]".to_string(),
            });
        }
        self.dns.add(DOMAIN, name, RecordType::TXT, value);
        Ok(())
    }

    async fn remove(&self, name: &str, value: &str) -> Result<(), ChallengeFailure> {
        self.removed.fetch_add(1, Ordering::Relaxed);
        self.dns.remove(DOMAIN, name, RecordType::TXT, Some(value));
        Ok(())
    }
}

#[tokio::test]
async fn the_sn_challenge_of_a_commit_passes_only_through_the_delegation() {
    let dns = FakeDns::example();
    dns.sn_serves(DOMAIN, RELAY_IP);
    let run = |refused: bool| {
        let writer = Arc::new(SnWriter {
            dns: dns.clone(),
            refused,
            removed: Default::default(),
        });
        let trial = run_challenge(
            dns.clone(),
            writer.clone(),
            DOMAIN.to_string(),
            vec![SN_NS.to_string()],
            fast(),
        );
        async move { (trial.await, writer.removed.load(Ordering::Relaxed)) }
    };
    // Not delegated: the SN has it, the world does not.
    let (outcome, removed) = run(false).await;
    assert_eq!(outcome.failure.unwrap().code, "challenge_not_visible");
    assert_eq!(removed, 1);
    dns.delegate("example.com", DOMAIN, &[SN_NS]);
    let (outcome, removed) = run(false).await;
    assert_eq!(outcome, ChallengeOutcome::pass());
    assert_eq!(removed, 1);
    let (outcome, _) = run(true).await;
    assert_eq!(outcome.failure.unwrap().code, "challenge_write_failed");
    assert!(dns
        .values(
            DOMAIN,
            &format!("_acme-challenge.{DOMAIN}"),
            RecordType::TXT
        )
        .is_empty());
}

#[tokio::test]
async fn a_domain_is_inspected_where_it_is_hosted() {
    let world = world();
    let binding = FakeBinding::default();
    world
        .dns
        .add("example.com", DOMAIN, RecordType::A, "192.0.2.1");
    let found = world
        .service
        .inspect_domain("Home.Example.com.", NetId::Nat, "alice", Some(&binding))
        .await
        .unwrap();
    assert_eq!(found.domain, DOMAIN);
    assert_eq!(found.zone_apex, "example.com");
    assert_eq!(
        (found.is_apex, found.delegated_to_sn, found.bound),
        (false, false, Some(false))
    );
    assert_eq!(found.recommended, DomainHostingMode::Sn);
    assert_eq!(found.existing.len(), 1);
    assert_eq!(
        found.blocked,
        BlockedModes {
            sn: None,
            manual: None,
            dns_api: None
        }
    );

    let apex = world
        .service
        .inspect_domain("example.com", NetId::Nat, "alice", None)
        .await
        .unwrap();
    assert_eq!((apex.is_apex, apex.bound), (true, None));
    assert_eq!(apex.recommended, DomainHostingMode::Manual);
    assert_eq!(
        apex.blocked,
        BlockedModes {
            sn: Some("apex"),
            manual: Some("apex_needs_subdomain"),
            dns_api: Some("apex_needs_subdomain"),
        }
    );
    let wan = world
        .service
        .inspect_domain("example.com", NetId::Wan, "alice", None)
        .await
        .unwrap();
    assert_eq!((wan.blocked.manual, wan.blocked.dns_api), (None, None));

    let cloudflare = ["amy.ns.cloudflare.com", "bob.ns.cloudflare.com"];
    world.dns.zone("example.com", &cloudflare);
    world.dns.delegate("com", "example.com", &cloudflare);
    let apex = world
        .service
        .inspect_domain("example.com", NetId::Nat, "alice", None)
        .await
        .unwrap();
    assert_eq!(
        (apex.provider, apex.provider_apex_cname),
        (Some("cloudflare"), true)
    );
    assert_eq!(apex.recommended, DomainHostingMode::DnsApi);
    assert_eq!((apex.blocked.manual, apex.blocked.dns_api), (None, None));

    world.dns.delegate("example.com", DOMAIN, &[SN_NS]);
    let sn = world
        .service
        .inspect_domain(DOMAIN, NetId::Nat, "alice", None)
        .await
        .unwrap();
    assert!(sn.delegated_to_sn);
    assert_eq!(sn.zone_apex, "example.com");
    assert_eq!(sn.provider, Some("cloudflare"));
    assert_eq!(sn.recommended, DomainHostingMode::Sn);

    for (domain, code) in [
        ("nope.com", "domain_not_found"),
        ("*.example.com", "invalid_setup"),
        ("bob.web3.buckyos.ai", "invalid_setup"),
    ] {
        let error = world
            .service
            .inspect_domain(domain, NetId::Nat, "alice", None)
            .await
            .unwrap_err();
        assert_eq!(error.code, code, "{domain}");
    }
    world.dns.offline.store(true, Ordering::Relaxed);
    let error = world
        .service
        .inspect_domain(DOMAIN, NetId::Nat, "alice", None)
        .await
        .unwrap_err();
    assert_eq!(error.code, "dns_lookup_failed");
}

#[tokio::test]
async fn uploads_are_limited_and_rejected_ones_are_not_kept() {
    let world = world();
    let too_large = STANDARD.encode(vec![0u8; MAX_CERTIFICATE_BYTES + 1]);
    let error = world
        .service
        .inspect_certificate(DOMAIN, &[too_large], None)
        .await
        .unwrap_err();
    assert_eq!(error.code, "certificate_too_large");
    let half = STANDARD.encode(vec![0u8; MAX_CERTIFICATE_BYTES / 2 + 1]);
    let error = world
        .service
        .inspect_certificate(DOMAIN, &[half.clone(), half], None)
        .await
        .unwrap_err();
    assert_eq!(error.code, "certificate_too_large");
    let error = world
        .service
        .inspect_certificate(DOMAIN, &["not base64!".to_string()], None)
        .await
        .unwrap_err();
    assert_eq!(error.code, "certificate_unreadable");

    *world.certificates.inspection.lock().unwrap() =
        Some(inspection(DOMAIN, CheckLevel::Reject));
    let response = world
        .service
        .inspect_certificate(DOMAIN, &[STANDARD.encode("x")], None)
        .await
        .unwrap();
    assert_eq!(response.certificate_id, None);
}

async fn commit(
    world: &World,
    setup: &DomainSetup,
    credential_id: Option<&str>,
    certificate_id: Option<&str>,
    accept_warnings: bool,
) -> DomainResult<DomainCommit> {
    world
        .service
        .prepare_commit(
            &CommitRequest {
                setup,
                credential_id,
                certificate_id,
                accept_warnings,
            },
            Some(&FakeBinding::default()),
            None,
            Trial::Run(Duration::from_secs(5)),
        )
        .await
}

#[tokio::test]
async fn a_commit_is_checked_by_the_node_and_not_by_the_page() {
    let world = world();
    let manual = setup(DomainHostingMode::Manual, NetId::Nat, &[]);
    let error = commit(&world, &manual, None, None, true)
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "certificate_missing");
    let certificate = certificate_id(&world).await;
    let error = commit(&world, &manual, None, Some(&certificate), true)
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "domain_not_ready");
    assert!(serde_json::from_str::<serde_json::Value>(&error.detail)
        .unwrap()
        .is_array());

    write_plan(&world, &manual);
    let ready = commit(&world, &manual, None, Some(&certificate), false)
        .await
        .unwrap();
    ready.hosting.validate().unwrap();
    assert_eq!(ready.certificates.unwrap().len(), 2);

    // The certificate is inspected again, and its warnings need the user.
    *world.certificates.inspection.lock().unwrap() = Some(inspection(DOMAIN, CheckLevel::Warn));
    let error = commit(&world, &manual, None, Some(&certificate), false)
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "certificate_warning_unconfirmed");
    assert!(commit(&world, &manual, None, Some(&certificate), true)
        .await
        .is_ok());
    *world.certificates.inspection.lock().unwrap() =
        Some(inspection(DOMAIN, CheckLevel::Reject));
    let error = commit(&world, &manual, None, Some(&certificate), true)
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "certificate_rejected");

    world.dns.add(
        "example.com",
        &format!("ood1.{DOMAIN}"),
        RecordType::A,
        "192.0.2.1",
    );
    *world.certificates.inspection.lock().unwrap() = None;
    let error = commit(&world, &manual, None, Some(&certificate), true)
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "domain_not_ready");
    assert!(error.detail.contains("stale_record"));

    let binding = FakeBinding::default();
    *binding.bind_error.lock().unwrap() = Some(RPCErrors::ParseRequestError(
        "[SN:1016:domain_proof_failed] {}".to_string(),
    ));
    let error = world
        .service
        .prepare_commit(
            &CommitRequest {
                setup: &manual,
                credential_id: None,
                certificate_id: Some(&certificate),
                accept_warnings: true,
            },
            Some(&binding),
            None,
            Trial::Run(Duration::from_secs(5)),
        )
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "bind_domain_proof_failed");
}

#[tokio::test]
async fn a_dns_api_commit_needs_its_credential_and_a_passed_trial() {
    let world = world();
    let setup = setup(DomainHostingMode::DnsApi, NetId::Nat, &[]);
    assert_eq!(
        commit(&world, &setup, None, None, false)
            .await
            .err()
            .unwrap()
            .code,
        "credential_missing"
    );
    let id = world
        .service
        .apply(&setup, token(), &[])
        .await
        .unwrap()
        .credential_id
        .unwrap();
    let ready = commit(&world, &setup, Some(&id), None, false)
        .await
        .unwrap();
    assert_eq!(ready.hosting.provider.as_deref(), Some("cloudflare"));
    assert_eq!(ready.hosting.credential_id.as_deref(), Some(id.as_str()));
    assert!(ready.certificates.is_none());
    let error = commit(&world, &setup, Some(&id), Some("x"), false)
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "invalid_setup");
}

#[test]
fn back_to_automatic_certificates_drops_the_manual_mark() {
    use cyfs_identity_cert::CertManager;
    let root = tempfile::tempdir().unwrap();
    let certificates = FakeCertificates::default();
    for host in certificate_hosts(DOMAIN) {
        certificates.put(&host, CertManager::Manual, u64::MAX);
    }
    let commit = DomainCommit {
        hosting: DomainHosting {
            schema_version: DOMAIN_HOSTING_SCHEMA_VERSION,
            mode: DomainHostingMode::Sn,
            certificate: DomainCertificateSource::Acme,
            domain: DOMAIN.to_string(),
            provider: None,
            credential_id: None,
            acme_issuer: None,
        },
        credential: None,
        certificates: None,
    };
    install_domain(root.path(), &certificates, &commit).unwrap();
    for host in certificate_hosts(DOMAIN) {
        assert_eq!(certificates.manager(&host), Some(CertManager::Acme));
    }
}

#[tokio::test]
async fn the_real_inspection_refuses_what_is_no_certificate() {
    let root = tempfile::tempdir().unwrap();
    let world = world();
    let service = DomainService::new(
        SnNames::new("buckyos.ai"),
        world.dns.clone(),
        Arc::new(DnsServices),
        Arc::new(FakeOwnerKeys),
        Arc::new(IdentityCertificates {
            roots: buckyos_api::identity_roots_for_buckyos_root(root.path()),
        }),
    );
    let response = service
        .inspect_certificate(DOMAIN, &[STANDARD.encode("nothing")], None)
        .await
        .unwrap();
    assert!(response.inspection.rejected());
    assert_eq!(response.certificate_id, None);
    assert!(matches!(service.certificates().installed(DOMAIN), Ok(None)));
    service.certificates().clear_manual_mark(DOMAIN).unwrap();
}

#[test]
fn credential_ids_fit_a_file_name() {
    let id = new_credential_id(&format!("{}.example.com", "a".repeat(63)));
    assert!(id.len() <= 64);
    assert!(id
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
}
