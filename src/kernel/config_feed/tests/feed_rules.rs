mod common;

use std::sync::atomic::Ordering;
use std::time::Duration;

use common::*;
use config_feed::*;
use serde_json::json;
use std::result::Result;

fn base_items() -> Vec<FeedItem> {
    vec![
        item("model_driver", "openai", 100, json!({"v": "pre-openai"})),
        item("provider_rules", "openai", 100, json!({"v": "pre-rules"})),
    ]
}

fn rejected_reason(o: &SourceOutcome) -> String {
    match o {
        SourceOutcome::Rejected { reason, .. } => reason.clone(),
        other => panic!("expected rejection, got {other:?}"),
    }
}

fn source_a(status: &FeedStatus) -> &SourceStatus {
    status.sources.iter().find(|s| s.url == SRC_A).unwrap()
}

/// Env with publisher `p` (trust 100) and source A configured.
async fn env_with(p: &TestKey) -> Env {
    let env = Env::new(base_items());
    env.settings.set_publishers(&[p.entry(100)]);
    env.settings.set_sources(&[SRC_A]);
    env
}

async fn assert_unchanged(feed: &ConfigFeed, before: &MergedSet) {
    let now = feed.current();
    assert_eq!(now.generation, before.generation);
    assert_eq!(now.digest, before.digest);
}

#[tokio::test]
async fn accepts_a_valid_snapshot() {
    let p = TestKey::new("did:web:publisher.example");
    let env = env_with(&p).await;
    let feed = env.open().await;
    assert_eq!(feed.current().generation, 1);
    let newer = item("model_driver", "openai", 200, json!({"v": "cloud"}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0 - 10, &[newer.clone()]),
        &[newer.clone()],
    );

    let mut rx = feed.subscribe();
    let report = feed.check_now().await.unwrap();
    assert!(matches!(
        outcome(&report, 0),
        SourceOutcome::Accepted { new_items: 1, .. }
    ));
    assert_eq!(report.generation, 2);
    assert!(rx.has_changed().unwrap());
    assert_eq!(*rx.borrow_and_update(), 2);
    let merged = feed.current();
    assert_eq!(
        selected_id(&merged, "model_driver", "openai"),
        Some(newer.obj_id.clone())
    );
    assert_eq!(
        merged.get("model_driver", "openai").unwrap().origin,
        ItemOrigin::Publisher {
            did: p.did.clone(),
            snapshot_iat: T0 - 10
        }
    );
    assert!(env
        .feed_root()
        .join("publishers")
        .join(did_file_name(&p.did))
        .join("snapshot.jwt")
        .exists());
    let status = feed.status().await;
    assert_eq!(
        status
            .publishers
            .iter()
            .find(|x| x.did == p.did)
            .unwrap()
            .snapshot
            .as_ref()
            .unwrap()
            .iat,
        T0 - 10
    );
    assert_eq!(source_a(&status).last_result.as_deref(), Some("accepted"));
}

#[tokio::test]
async fn unknown_and_negative_trust_publishers_rejected() {
    let stranger = TestKey::new("did:web:stranger.example");
    let p = TestKey::new("did:web:publisher.example");
    let env = env_with(&p).await;
    let feed = env.open().await;
    let before = feed.current();
    let x = item("model_driver", "openai", 500, json!({"v": "evil"}));

    env.fetcher.publish(
        SRC_A,
        "stable",
        &stranger.sign("stable", T0, &[x.clone()]),
        &[x.clone()],
    );
    let report = feed.check_now().await.unwrap();
    assert!(rejected_reason(outcome(&report, 0)).contains("not in the trust table"));
    assert_unchanged(&feed, &before).await;

    let mut entry = p.entry(100);
    entry.trust = [("aicc".to_string(), -5), ("*".to_string(), 100)].into();
    env.settings.set_publishers(&[entry]);
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0, &[x.clone()]),
        &[x.clone()],
    );
    let report = feed.check_now().await.unwrap();
    let reason = rejected_reason(outcome(&report, 0));
    assert!(reason.contains("not allowed"), "{reason}");
    assert_unchanged(&feed, &before).await;
    let status = feed.status().await;
    let ps = status.publishers.iter().find(|x| x.did == p.did).unwrap();
    assert_eq!(ps.trust, -5);
    assert!(ps.last_rejection.is_some());
    assert!(
        status.publishers.iter().all(|x| x.did != stranger.did),
        "unverified claims never reach publisher status"
    );
}

#[tokio::test]
async fn kid_mismatch_rejected() {
    let p = TestKey::new("did:web:p.example");
    let q = TestKey::new("did:web:q.example");
    let env = Env::new(base_items());
    env.settings.set_publishers(&[p.entry(100), q.entry(100)]);
    env.settings.set_sources(&[SRC_A]);
    let feed = env.open().await;
    let before = feed.current();
    let x = item("model_driver", "openai", 500, json!({"v": "x"}));

    // p's kid, but the claims say q.
    let mut claims = p.claims("stable", T0, &[x.clone()]);
    claims.publisher = q.did.clone();
    let jwt = sign_snapshot(&claims, &p.enc, &p.kid).unwrap();
    env.fetcher.publish(SRC_A, "stable", &jwt, &[x.clone()]);
    let report = feed.check_now().await.unwrap();
    assert!(rejected_reason(outcome(&report, 0)).contains("belongs to"));

    // p's kid, signed with q's key.
    let jwt = sign_snapshot(&p.claims("stable", T0, &[x.clone()]), &q.enc, &p.kid).unwrap();
    env.fetcher.publish(SRC_A, "stable", &jwt, &[x.clone()]);
    let report = feed.check_now().await.unwrap();
    assert!(rejected_reason(outcome(&report, 0)).contains("signature"));
    assert_unchanged(&feed, &before).await;
}

#[tokio::test]
async fn wrong_namespace_or_channel_rejected() {
    let p = TestKey::new("did:web:p.example");
    let env = env_with(&p).await;
    let feed = env.open().await;
    let before = feed.current();

    let other = build_item("other", "model_driver", "openai", 500, 1, json!({})).unwrap();
    let claims = build_snapshot(&p.did, "other", "stable", T0, T0 + 100, &[other]).unwrap();
    env.fetcher.put(
        &MapFetcher::snapshot_url(SRC_A, "stable"),
        p.sign_claims(claims).as_bytes(),
    );
    let report = feed.check_now().await.unwrap();
    assert!(rejected_reason(outcome(&report, 0)).contains("namespace"));

    let x = item("model_driver", "openai", 500, json!({}));
    env.fetcher
        .publish(SRC_A, "stable", &p.sign("beta", T0, &[x.clone()]), &[x]);
    let report = feed.check_now().await.unwrap();
    assert!(rejected_reason(outcome(&report, 0)).contains("channel"));
    assert_unchanged(&feed, &before).await;
}

#[tokio::test]
async fn iat_ahead_rejected() {
    let p = TestKey::new("did:web:p.example");
    let env = env_with(&p).await;
    let feed = env.open().await;
    let before = feed.current();
    let x = item("model_driver", "openai", 500, json!({}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0 + MAX_FUTURE_SKEW_SECS + 1, &[x.clone()]),
        &[x.clone()],
    );
    let report = feed.check_now().await.unwrap();
    assert!(rejected_reason(outcome(&report, 0)).contains("ahead"));

    let future_item = item("model_driver", "openai", T0 + 2 * 86400, json!({}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0, &[future_item.clone()]),
        &[future_item],
    );
    let report = feed.check_now().await.unwrap();
    assert!(rejected_reason(outcome(&report, 0)).contains("ahead"));
    assert_unchanged(&feed, &before).await;
}

#[tokio::test]
async fn rollback_and_same_iat_conflict_rejected() {
    let p = TestKey::new("did:web:p.example");
    let env = env_with(&p).await;
    let feed = env.open().await;
    let v2 = item("model_driver", "openai", 300, json!({"v": 2}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0 - 100, &[v2.clone()]),
        &[v2.clone()],
    );
    feed.check_now().await.unwrap();
    let accepted = feed.current();

    let v1 = item("model_driver", "openai", 200, json!({"v": 1}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0 - 200, &[v1.clone()]),
        &[v1],
    );
    let report = feed.check_now().await.unwrap();
    assert!(rejected_reason(outcome(&report, 0)).contains("rollback"));
    assert_unchanged(&feed, &accepted).await;

    let v3 = item("model_driver", "openai", 300, json!({"v": 3}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0 - 100, &[v3.clone()]),
        &[v3],
    );
    let report = feed.check_now().await.unwrap();
    assert!(rejected_reason(outcome(&report, 0)).contains("conflict"));
    assert_unchanged(&feed, &accepted).await;
    assert_eq!(
        selected_id(&feed.current(), "model_driver", "openai"),
        Some(v2.obj_id)
    );
}

#[tokio::test]
async fn same_snapshot_from_two_urls_accepted_once() {
    let p = TestKey::new("did:web:p.example");
    let env = Env::new(base_items());
    env.settings.set_publishers(&[p.entry(100)]);
    env.settings.set_sources(&[SRC_A, SRC_B]);
    let feed = env.open().await;
    let x = item("model_driver", "openai", 300, json!({"v": "x"}));
    let jwt = p.sign("stable", T0, &[x.clone()]);
    env.fetcher.publish(SRC_A, "stable", &jwt, &[x.clone()]);
    env.fetcher.publish(SRC_B, "stable", &jwt, &[x.clone()]);

    let report = feed.check_now().await.unwrap();
    assert!(matches!(
        outcome(&report, 0),
        SourceOutcome::Accepted { .. }
    ));
    assert!(matches!(
        outcome(&report, 1),
        SourceOutcome::Unchanged {
            repaired_items: 0,
            ..
        }
    ));
    assert_eq!(report.generation, report.generation_before + 1);
    assert_eq!(env.fetcher.count(&MapFetcher::item_url(SRC_A, &x)), 1);
    assert_eq!(env.fetcher.count(&MapFetcher::item_url(SRC_B, &x)), 0);
    let status = feed.status().await;
    let ps = status.publishers.iter().find(|s| s.did == p.did).unwrap();
    assert_eq!(
        ps.snapshot.as_ref().unwrap().fetched_from.as_deref(),
        Some(SRC_A)
    );

    let again = feed.check_now().await.unwrap();
    assert_eq!(again.generation, report.generation);
    assert!(!again.digest_changed);
}

#[tokio::test]
async fn objid_mismatch_rejected_and_nothing_cached() {
    let p = TestKey::new("did:web:p.example");
    let env = env_with(&p).await;
    let feed = env.open().await;
    let before = feed.current();
    let x = item("model_driver", "openai", 300, json!({"v": "real"}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0, &[x.clone()]),
        &[x.clone()],
    );
    let tampered = item("model_driver", "openai", 300, json!({"v": "tampered"}));
    env.fetcher.put(
        &MapFetcher::item_url(SRC_A, &x),
        tampered.canonical_json().unwrap().as_bytes(),
    );
    let report = feed.check_now().await.unwrap();
    assert!(rejected_reason(outcome(&report, 0)).contains("ObjId mismatch"));
    assert_unchanged(&feed, &before).await;
    assert!(!env
        .feed_root()
        .join("publishers")
        .join(did_file_name(&p.did))
        .exists());
    assert_eq!(
        std::fs::read_dir(env.feed_root().join("objects"))
            .unwrap()
            .count(),
        0
    );
}

#[tokio::test]
async fn not_published_and_fetch_failures_back_off() {
    let p = TestKey::new("did:web:p.example");
    let env = env_with(&p).await;
    let feed = env.open().await;
    let report = feed.check_now().await.unwrap();
    assert_eq!(outcome(&report, 0), &SourceOutcome::NotPublished);
    let status = feed.status().await;
    assert_eq!(source_a(&status).consecutive_failures, 0);
    assert!(source_a(&status).last_success_at.is_some());

    env.fetcher.fail.store(true, Ordering::SeqCst);
    feed.check_now().await.unwrap();
    let status = feed.status().await;
    let s = source_a(&status);
    assert_eq!(s.consecutive_failures, 1);
    assert_eq!(s.next_check_at, Some(T0 + 60));
    feed.check_now().await.unwrap();
    let status = feed.status().await;
    let s = source_a(&status);
    assert_eq!(s.consecutive_failures, 2);
    assert_eq!(s.next_check_at, Some(T0 + 120));
    assert!(s.last_error.as_ref().unwrap().contains("network down"));
}

#[tokio::test]
async fn validate_merged_failure_rejects_snapshot() {
    let p = TestKey::new("did:web:p.example");
    let env = env_with(&p).await;
    let feed = env.open().await;
    let before = feed.current();
    let bad = item("model_driver", "openai", 300, json!({"bad_merged": true}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0 - 50, &[bad.clone()]),
        &[bad],
    );
    let report = feed.check_now().await.unwrap();
    assert!(matches!(
        outcome(&report, 0),
        SourceOutcome::MergeRejected { .. }
    ));
    assert_unchanged(&feed, &before).await;
    assert!(!env
        .feed_root()
        .join("publishers")
        .join(did_file_name(&p.did))
        .exists());
    let status = feed.status().await;
    let failure = status.last_compose_error.unwrap();
    assert_eq!(failure.publisher.as_deref(), Some(p.did.as_str()));
    assert_eq!(failure.snapshot_iat, Some(T0 - 50));

    let good = item("model_driver", "openai", 400, json!({"v": "fixed"}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0 - 40, &[good.clone()]),
        &[good.clone()],
    );
    let report = feed.check_now().await.unwrap();
    assert!(matches!(
        outcome(&report, 0),
        SourceOutcome::Accepted { .. }
    ));
    assert_eq!(report.generation, before.generation + 1);
    assert!(feed.status().await.last_compose_error.is_none());
}

#[tokio::test]
async fn invalid_supported_item_rejects_snapshot_unsupported_is_kept() {
    let p = TestKey::new("did:web:p.example");
    let env = env_with(&p).await;
    let feed = env.open().await;
    let before = feed.current();
    let invalid = item("model_driver", "openai", 300, json!({"invalid": true}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0 - 50, &[invalid.clone()]),
        &[invalid],
    );
    let report = feed.check_now().await.unwrap();
    assert!(rejected_reason(outcome(&report, 0)).contains("invalid"));
    assert_unchanged(&feed, &before).await;

    let future = item_v("model_driver", "openai", 400, 2, json!({"v": "schema 2"}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0 - 40, &[future.clone()]),
        &[future.clone()],
    );
    let report = feed.check_now().await.unwrap();
    assert!(matches!(
        outcome(&report, 0),
        SourceOutcome::Accepted { .. }
    ));
    let merged = feed.current();
    let selected = merged.get("model_driver", "openai").unwrap();
    assert_eq!(selected.origin, ItemOrigin::Preinstalled);
    assert!(selected
        .shadowed
        .iter()
        .any(|s| s.reason == ShadowReason::UnsupportedSchema && s.obj_id == future.obj_id));
}

#[tokio::test]
async fn trust_change_waits_for_next_pull() {
    let official = TestKey::new("did:web:buckyos.org");
    let env = {
        let mut env = Env::new(base_items());
        env.layers = vec![TestLayer::new("local_dir", 900)];
        env
    };
    env.settings.set_publishers(&[official.entry(100)]);
    env.settings.set_sources(&[SRC_A]);
    let feed = env.open().await;
    let cloud = item("model_driver", "openai", 300, json!({"v": "cloud"}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &official.sign("stable", T0, &[cloud.clone()]),
        &[cloud.clone()],
    );
    feed.check_now().await.unwrap();
    assert_eq!(
        selected_id(&feed.current(), "model_driver", "openai"),
        Some(cloud.obj_id.clone())
    );

    env.settings.set_publishers(&[official.entry(-1)]);
    env.layers[0].set("r1", vec![item("known_provider", "x", 1, json!({}))]);
    feed.reload_local().await.unwrap();
    let merged = feed.current();
    assert!(
        merged.get("known_provider", "x").is_some(),
        "local change applied"
    );
    assert_eq!(
        selected_id(&merged, "model_driver", "openai"),
        Some(cloud.obj_id.clone()),
        "trust change is not applied by a local reload"
    );

    let report = feed.check_now().await.unwrap();
    assert!(matches!(
        outcome(&report, 0),
        SourceOutcome::Rejected { .. }
    ));
    let merged = feed.current();
    let selected = merged.get("model_driver", "openai").unwrap();
    assert_eq!(
        selected.origin,
        ItemOrigin::Preinstalled,
        "preinstalled stays the base"
    );
    assert_eq!(selected.shadowed[0].reason, ShadowReason::NotTrusted);
    assert_eq!(report.generation, report.generation_before + 1);
    let status = feed.status().await;
    let ps = status
        .publishers
        .iter()
        .find(|s| s.did == official.did)
        .unwrap();
    assert_eq!(ps.trust, -1);
    assert_eq!(ps.trust_in_effect, Some(-1));
}

#[tokio::test]
async fn trust_between_publishers_applies_at_check_now() {
    let a = TestKey::new("did:web:a.example");
    let b = TestKey::new("did:web:b.example");
    let env = Env::new(base_items());
    env.settings.set_publishers(&[a.entry(100), b.entry(50)]);
    env.settings.set_sources(&[SRC_A, SRC_B]);
    let feed = env.open().await;
    let from_a = item("model_driver", "openai", 200, json!({"v": "a"}));
    let from_b = item("model_driver", "openai", 300, json!({"v": "b"}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &a.sign("stable", T0, &[from_a.clone()]),
        &[from_a.clone()],
    );
    env.fetcher.publish(
        SRC_B,
        "stable",
        &b.sign("stable", T0, &[from_b.clone()]),
        &[from_b.clone()],
    );
    feed.check_now().await.unwrap();
    assert_eq!(
        selected_id(&feed.current(), "model_driver", "openai"),
        Some(from_a.obj_id.clone())
    );

    env.settings.set_publishers(&[a.entry(100), b.entry(200)]);
    assert_eq!(
        selected_id(&feed.current(), "model_driver", "openai"),
        Some(from_a.obj_id)
    );
    let status = feed.status().await;
    let bs = status.publishers.iter().find(|s| s.did == b.did).unwrap();
    assert_eq!(
        (bs.trust, bs.trust_in_effect),
        (50, Some(50)),
        "status shows last-read settings"
    );
    feed.check_now().await.unwrap();
    assert_eq!(
        selected_id(&feed.current(), "model_driver", "openai"),
        Some(from_b.obj_id)
    );
}

#[tokio::test]
async fn delisted_item_falls_back_and_objects_are_collected() {
    let p = TestKey::new("did:web:p.example");
    let env = env_with(&p).await;
    let feed = env.open().await;
    let a = item("model_driver", "openai", 300, json!({"v": "cloud"}));
    let extra = item("model_driver", "extra", 300, json!({"v": "extra"}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0 - 100, &[a.clone(), extra.clone()]),
        &[a.clone(), extra.clone()],
    );
    feed.check_now().await.unwrap();
    assert_eq!(
        selected_id(&feed.current(), "model_driver", "openai"),
        Some(a.obj_id.clone())
    );

    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0 - 50, &[extra.clone()]),
        &[extra.clone()],
    );
    feed.check_now().await.unwrap();
    let merged = feed.current();
    assert_eq!(
        merged.get("model_driver", "openai").unwrap().origin,
        ItemOrigin::Preinstalled
    );
    let objects: Vec<String> = std::fs::read_dir(env.feed_root().join("objects"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(objects, vec![item_file_name(&extra.obj_id)]);
}

#[tokio::test]
async fn exp_passed_only_warns() {
    let p = TestKey::new("did:web:p.example");
    let env = env_with(&p).await;
    let feed = env.open().await;
    let x = item("model_driver", "openai", 300, json!({"v": "x"}));
    let mut claims = p.claims("stable", T0 - 1000, &[x.clone()]);
    claims.exp = T0 - 10;
    env.fetcher
        .publish(SRC_A, "stable", &p.sign_claims(claims), &[x.clone()]);
    let report = feed.check_now().await.unwrap();
    assert!(matches!(
        outcome(&report, 0),
        SourceOutcome::Accepted { .. }
    ));
    let status = feed.status().await;
    assert!(
        status
            .publishers
            .iter()
            .find(|s| s.did == p.did)
            .unwrap()
            .expired
    );
    assert_eq!(
        selected_id(&feed.current(), "model_driver", "openai"),
        Some(x.obj_id)
    );
}

#[tokio::test]
async fn settings_read_failure_skips_the_check() {
    let p = TestKey::new("did:web:p.example");
    let env = env_with(&p).await;
    let feed = env.open().await;
    env.settings.fail.store(true, Ordering::SeqCst);
    let err = feed.check_now().await.unwrap_err();
    assert!(matches!(err, FeedError::Settings(_)));
    assert!(env.fetcher.requests().is_empty());
    assert!(feed.status().await.settings_error.is_some());
}

#[tokio::test]
async fn restart_offline_uses_saved_state() {
    let p = TestKey::new("did:web:p.example");
    let env = env_with(&p).await;
    let feed = env.open().await;
    let x = item("model_driver", "openai", 300, json!({"v": "x"}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0, &[x.clone()]),
        &[x.clone()],
    );
    feed.check_now().await.unwrap();
    let before = feed.current();
    drop(feed);

    env.fetcher.fail.store(true, Ordering::SeqCst);
    env.settings.fail.store(true, Ordering::SeqCst);
    let requests = env.fetcher.requests().len();
    let calls = env.consumer.merged_calls.load(Ordering::SeqCst);
    let feed = env.open().await;
    assert_eq!(*feed.current(), *before);
    assert_eq!(env.fetcher.requests().len(), requests, "no network at open");
    assert_eq!(
        env.consumer.merged_calls.load(Ordering::SeqCst),
        calls,
        "no re-validation"
    );
    assert_eq!(feed.status().await.startup, StartupMode::SavedState);
}

#[tokio::test]
async fn preinstalled_change_recomposes_only_changed_items() {
    let p = TestKey::new("did:web:p.example");
    let pre_v1 = vec![
        item("model_driver", "a", 100, json!({"v": "a1"})),
        item("model_driver", "b", 100, json!({"v": "b1"})),
    ];
    let mut env = Env::new(pre_v1);
    env.settings.set_publishers(&[p.entry(100)]);
    env.settings.set_sources(&[SRC_A]);
    let feed = env.open().await;
    let ra = item("model_driver", "a", 150, json!({"v": "a-cloud"}));
    let rb = item("model_driver", "b", 150, json!({"v": "b-cloud"}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0, &[ra.clone(), rb.clone()]),
        &[ra.clone(), rb.clone()],
    );
    feed.check_now().await.unwrap();
    let before = feed.current();
    drop(feed);

    let a2 = item("model_driver", "a", 200, json!({"v": "a2"}));
    env.preinstalled = vec![
        a2.clone(),
        item("model_driver", "b", 100, json!({"v": "b1"})),
    ];
    env.settings.fail.store(true, Ordering::SeqCst);
    env.fetcher.fail.store(true, Ordering::SeqCst);
    let feed = env.open().await;
    let after = feed.current();
    assert_eq!(feed.status().await.startup, StartupMode::Recomposed);
    assert_eq!(selected_id(&after, "model_driver", "a"), Some(a2.obj_id));
    assert_eq!(selected_id(&after, "model_driver", "b"), Some(rb.obj_id));
    assert_eq!(
        after.get("model_driver", "b").unwrap(),
        before.get("model_driver", "b").unwrap()
    );
    assert_eq!(after.generation, before.generation + 1);
}

#[tokio::test]
async fn generation_floor() {
    let mut env = Env::new(base_items());
    env.floor = 30;
    assert_eq!(env.open().await.current().generation, 30);
    env.floor = 40;
    assert_eq!(env.open().await.current().generation, 40);
    env.floor = 10;
    assert_eq!(env.open().await.current().generation, 40);

    let fresh = Env::new(base_items());
    assert_eq!(fresh.open().await.current().generation, 1);
}

#[tokio::test]
async fn local_layers_reload_and_rejection() {
    let mut env = Env::new(base_items());
    let dir = TestLayer::new("local_dir", 900);
    let sys = TestLayer::new("system_config", 1000);
    dir.set(
        "d1",
        vec![item("model_driver", "openai", 1, json!({"v": "dir"}))],
    );
    env.layers = vec![dir.clone(), sys.clone()];
    let feed = env.open().await;
    let merged = feed.current();
    let s = merged.get("model_driver", "openai").unwrap();
    assert_eq!(
        s.origin,
        ItemOrigin::Local {
            layer_id: "local_dir".into()
        }
    );
    assert_eq!(s.trust, 900);

    let sys_item = item("model_driver", "openai", 1, json!({"v": "sys"}));
    sys.set("s1", vec![sys_item.clone()]);
    feed.reload_local().await.unwrap();
    assert_eq!(
        selected_id(&feed.current(), "model_driver", "openai"),
        Some(sys_item.obj_id.clone())
    );
    assert_eq!(feed.current().generation, merged.generation + 1);

    let before = feed.current();
    sys.set(
        "s2",
        vec![item(
            "model_driver",
            "openai",
            1,
            json!({"bad_merged": true}),
        )],
    );
    assert!(matches!(
        feed.reload_local().await,
        Err(FeedError::Validation(_))
    ));
    assert_unchanged(&feed, &before).await;
    assert!(feed.status().await.local_error.is_some());

    sys.fail.store(true, Ordering::SeqCst);
    assert!(matches!(
        feed.reload_local().await,
        Err(FeedError::LocalLayer(_))
    ));
    assert_unchanged(&feed, &before).await;
}

#[tokio::test]
async fn missing_object_is_repaired_on_next_pull() {
    let p = TestKey::new("did:web:p.example");
    let env = env_with(&p).await;
    let feed = env.open().await;
    let x = item("model_driver", "openai", 300, json!({"v": "x"}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0, &[x.clone()]),
        &[x.clone()],
    );
    feed.check_now().await.unwrap();
    drop(feed);
    std::fs::remove_file(
        env.feed_root()
            .join("objects")
            .join(item_file_name(&x.obj_id)),
    )
    .unwrap();

    let feed = env.open().await;
    assert_eq!(feed.status().await.startup, StartupMode::Recomposed);
    assert_eq!(
        feed.current().get("model_driver", "openai").unwrap().origin,
        ItemOrigin::Preinstalled
    );
    let report = feed.check_now().await.unwrap();
    assert!(matches!(
        outcome(&report, 0),
        SourceOutcome::Unchanged {
            repaired_items: 1,
            ..
        }
    ));
    assert_eq!(
        selected_id(&feed.current(), "model_driver", "openai"),
        Some(x.obj_id)
    );
}

#[tokio::test]
async fn corrupt_state_recomposes() {
    let p = TestKey::new("did:web:p.example");
    let env = env_with(&p).await;
    let feed = env.open().await;
    let x = item("model_driver", "openai", 300, json!({"v": "x"}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0, &[x.clone()]),
        &[x.clone()],
    );
    feed.check_now().await.unwrap();
    let before = feed.current();
    drop(feed);
    std::fs::write(
        env.feed_root().join("merged").join("state.json"),
        b"{ not json",
    )
    .unwrap();
    let feed = env.open().await;
    assert_eq!(feed.status().await.startup, StartupMode::Recomposed);
    assert_eq!(feed.current().digest, before.digest);
    assert_eq!(
        feed.current().generation,
        1,
        "no stored generation, floor 0"
    );
}

#[tokio::test]
async fn bad_cache_falls_back_to_preinstalled_and_local() {
    let p = TestKey::new("did:web:p.example");
    let mut env = env_with(&p).await;
    let feed = env.open().await;
    let x = item("model_driver", "extra", 300, json!({"v": "fine today"}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0, &[x.clone()]),
        &[x.clone()],
    );
    feed.check_now().await.unwrap();
    drop(feed);

    // A new binary whose preinstalled items no longer combine with the cache.
    env.preinstalled = vec![item(
        "model_driver",
        "openai",
        100,
        json!({"v": "pre", "reject_extra": true}),
    )];
    struct Strict;
    #[async_trait::async_trait]
    impl FeedConsumer for Strict {
        fn supports(&self, _: &ItemHeader) -> bool {
            true
        }
        fn validate_item(&self, _: &FeedItem) -> Result<(), String> {
            Ok(())
        }
        async fn validate_merged(&self, merged: &MergedSet) -> Result<(), String> {
            if merged.get("model_driver", "extra").is_some() {
                Err("extra conflicts with openai".into())
            } else {
                Ok(())
            }
        }
    }
    let mut options = env.options();
    options.consumer = std::sync::Arc::new(Strict);
    let feed = ConfigFeed::open(options).await.unwrap();
    let status = feed.status().await;
    assert_eq!(status.startup, StartupMode::PreinstalledAndLocal);
    assert!(status.last_compose_error.is_some());
    assert!(feed.current().get("model_driver", "extra").is_none());
}

#[tokio::test]
async fn local_test_file_overrides_system_settings() {
    let p = TestKey::new("did:web:p.example");
    let mut env = Env::new(base_items());
    env.settings.set_publishers(&[p.entry(-1)]);
    let path = env.dir.path().join("etc/config_feed/local.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let doc = serde_json::json!({
        "publishers": [p.entry(100)],
        "sources": [{"url": format!("{SRC_A}/")}],
    });
    std::fs::write(&path, doc.to_string()).unwrap();
    env.local_test_file = Some(path);
    let feed = env.open().await;
    let x = item("model_driver", "openai", 300, json!({"v": "x"}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0, &[x.clone()]),
        &[x.clone()],
    );
    let report = feed.check_now().await.unwrap();
    assert!(matches!(
        outcome(&report, 0),
        SourceOutcome::Accepted { .. }
    ));
    let status = feed.status().await;
    assert_eq!(source_a(&status).origin, SettingOrigin::LocalTest);
    let ps = status.publishers.iter().find(|s| s.did == p.did).unwrap();
    assert_eq!(ps.origin, Some(SettingOrigin::LocalTest));
    assert!(status
        .publishers
        .iter()
        .any(|s| s.did == "did:web:buckyos.org" && s.origin == Some(SettingOrigin::Default)));
}

#[tokio::test]
async fn scheduler_pulls_and_shuts_down() {
    let p = TestKey::new("did:web:p.example");
    let env = Env::new(base_items());
    env.settings.set_publishers(&[p.entry(100)]);
    env.settings.set_sources(&[SRC_A]);
    let x = item("model_driver", "openai", 300, json!({"v": "x"}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &p.sign("stable", T0, &[x.clone()]),
        &[x.clone()],
    );
    let feed = env.open().await;
    let mut rx = feed.subscribe();
    feed.start().await;
    feed.start().await;
    tokio::time::timeout(Duration::from_secs(10), rx.changed())
        .await
        .expect("scheduler pulls the due source")
        .unwrap();
    assert_eq!(
        selected_id(&feed.current(), "model_driver", "openai"),
        Some(x.obj_id)
    );
    let status = feed.status().await;
    assert!(status.scheduler_running);
    let next = source_a(&status).next_check_at.unwrap();
    let interval = DEFAULT_INTERVAL_SECS;
    assert!(
        next >= T0 + interval * 9 / 10 && next <= T0 + interval * 11 / 10,
        "{next}"
    );
    feed.shutdown().await;
    assert!(!feed.status().await.scheduler_running);
}

#[tokio::test]
async fn a_publisher_removed_from_the_trust_table_is_forgotten_at_the_next_pull() {
    let kept = TestKey::new("did:web:kept.example");
    let removed = TestKey::new("did:web:removed.example");
    let env = Env::new(base_items());
    env.settings
        .set_publishers(&[kept.entry(50), removed.entry(60)]);
    env.settings.set_sources(&[SRC_A, SRC_B]);
    let feed = env.open().await;
    let from_kept = item("model_driver", "openai", 300, json!({"v": "kept"}));
    let from_removed = item("model_driver", "openai", 301, json!({"v": "removed"}));
    env.fetcher.publish(
        SRC_A,
        "stable",
        &kept.sign("stable", T0, &[from_kept.clone()]),
        &[from_kept.clone()],
    );
    env.fetcher.publish(
        SRC_B,
        "stable",
        &removed.sign("stable", T0, &[from_removed.clone()]),
        &[from_removed.clone()],
    );
    feed.check_now().await.unwrap();
    assert_eq!(
        selected_id(&feed.current(), "model_driver", "openai"),
        Some(from_removed.obj_id.clone())
    );
    let removed_dir = env
        .dir
        .path()
        .join("config_feed/aicc/publishers")
        .join(did_file_name(&removed.did));
    assert!(removed_dir.exists());

    // An explicit negative trust keeps the cache (and its rollback guard).
    env.settings
        .set_publishers(&[kept.entry(50), removed.entry(-1)]);
    feed.check_now().await.unwrap();
    assert!(removed_dir.exists());
    let selected = feed.current().get("model_driver", "openai").cloned().unwrap();
    assert_eq!(selected.item.obj_id, from_kept.obj_id);
    assert!(selected
        .shadowed
        .iter()
        .any(|c| c.reason == ShadowReason::NotTrusted));

    // Gone from the table: forgotten, no longer a candidate or in the status.
    env.settings.set_publishers(&[kept.entry(50)]);
    env.settings.set_sources(&[SRC_A]);
    feed.check_now().await.unwrap();
    assert!(!removed_dir.exists());
    let selected = feed.current().get("model_driver", "openai").cloned().unwrap();
    assert_eq!(selected.item.obj_id, from_kept.obj_id);
    assert!(selected.shadowed.iter().all(|c| !matches!(
        &c.origin,
        ItemOrigin::Publisher { did, .. } if did == &removed.did
    )));
    let status = feed.status().await;
    assert!(status.publishers.iter().all(|p| p.did != removed.did));
}
