#![allow(dead_code)]
#[path = "common/history.rs"]
mod history;
#[path = "common/reference.rs"]
mod reference;
use history::*;
use reference::*;

fn call(start: u64, end: u64, operation: Operation, observation: Observation) -> Call {
    Call {
        start,
        end,
        principal: "alice".into(),
        endpoint: "fixture".into(),
        wire: serde_json::Value::Null,
        evidence: serde_json::Value::Null,
        operation,
        observation,
    }
}
fn put(key: &str, expected: Option<u64>) -> Operation {
    Operation::Write(Action::Put {
        key: key.into(),
        value: "value".into(),
        expected,
    })
}
fn append() -> Operation {
    Operation::Write(Action::Append {
        scope: "alice".into(),
        request: "request".into(),
        message: "message".into(),
        proposed: 0,
        at: 1,
    })
}
fn log(id: u64) -> Log {
    Log {
        id,
        request: "request".into(),
        message: "message".into(),
    }
}
fn valid(calls: &[Call]) {
    assert!(matches!(check(calls, 100_000), Verdict::Valid { .. }));
}

#[test]
fn checker_rejects_lost_ack_stale_reads_duplicate_ids_and_double_cas() {
    for calls in [
        vec![
            call(1, 2, append(), Observation::Applied(Reply::Append(7))),
            call(3, 4, Operation::ReadLogs, Observation::Logs(vec![])),
        ],
        vec![
            call(1, 2, append(), Observation::Applied(Reply::Append(7))),
            call(3, 4, append(), Observation::Applied(Reply::Append(8))),
        ],
        vec![
            call(1, 4, put("a", Some(0)), Observation::Applied(Reply::Put(1))),
            call(2, 5, put("a", Some(0)), Observation::Applied(Reply::Put(2))),
        ],
        vec![
            call(1, 2, put("a", None), Observation::Applied(Reply::Put(1))),
            call(
                3,
                4,
                Operation::ReadMeta,
                Observation::Meta {
                    items: Default::default(),
                    revision: 0,
                },
            ),
        ],
        vec![
            call(1, 2, put("a", None), Observation::Applied(Reply::Put(1))),
            call(3, 4, put("b", None), Observation::Applied(Reply::Put(1))),
        ],
    ] {
        assert_eq!(check(&calls, 100_000), Verdict::Invalid);
    }
}

#[test]
fn checker_accepts_unknown_commits_after_timeout_and_noncontiguous_ids() {
    valid(&[
        call(1, 2, append(), Observation::Unknown),
        call(3, 4, Operation::ReadLogs, Observation::Logs(vec![])),
        call(5, 6, Operation::ReadLogs, Observation::Logs(vec![log(7)])),
    ]);
    valid(&[
        call(1, 2, append(), Observation::Unknown),
        call(3, 4, Operation::ReadLogs, Observation::Logs(vec![])),
        call(5, 6, append(), Observation::Applied(Reply::Append(7))),
        call(7, 8, Operation::ReadLogs, Observation::Logs(vec![log(7)])),
    ]);
    valid(&[
        call(1, 2, append(), Observation::Unknown),
        call(3, 4, Operation::ReadLogs, Observation::Logs(vec![log(7)])),
    ]);
    valid(&[
        call(1, 2, append(), Observation::Unknown),
        call(3, 4, Operation::ReadLogs, Observation::Logs(vec![])),
    ]);
    valid(&[
        call(1, 4, put("a", Some(0)), Observation::VersionConflict),
        call(2, 3, put("a", Some(0)), Observation::Applied(Reply::Put(1))),
    ]);
}

#[test]
fn checker_rejects_aba_resurrection_and_checks_global_revision() {
    let calls = vec![
        call(1, 2, put("a", Some(0)), Observation::Applied(Reply::Put(1))),
        call(
            3,
            4,
            Operation::Write(Action::Delete {
                key: "a".into(),
                expected: Some(1),
            }),
            Observation::Applied(Reply::Delete(Some(Meta {
                value: "value".into(),
                revision: 1,
            }))),
        ),
        call(5, 6, put("b", None), Observation::Applied(Reply::Put(3))),
        call(7, 8, put("a", Some(0)), Observation::Applied(Reply::Put(4))),
        call(9, 10, put("a", Some(1)), Observation::VersionConflict),
    ];
    valid(&calls);
    let mut wrong = calls.clone();
    wrong[4].observation = Observation::Applied(Reply::Put(5));
    assert_eq!(check(&wrong, 100_000), Verdict::Invalid);
    wrong = calls;
    wrong[2].observation = Observation::Applied(Reply::Put(2));
    assert_eq!(check(&wrong, 100_000), Verdict::Invalid);
}

#[test]
fn checker_never_reports_budget_or_scope_exhaustion_as_success() {
    assert!(matches!(check(&[], 100_000), Verdict::Inconclusive { .. }));
    let calls = vec![
        call(1, 4, put("a", None), Observation::Applied(Reply::Put(2))),
        call(2, 3, put("b", None), Observation::Applied(Reply::Put(1))),
    ];
    valid(&calls);
    assert!(matches!(check(&calls, 1), Verdict::Inconclusive { .. }));
    assert!(matches!(
        check(&vec![calls[0].clone(); 21], 100_000),
        Verdict::Inconclusive { .. }
    ));
    let mut invalid = calls.clone();
    invalid[0].end = 0;
    assert!(matches!(
        check(&invalid, 100_000),
        Verdict::Inconclusive { .. }
    ));
    invalid = calls;
    invalid[0].end = 240_000_000_001;
    assert!(matches!(
        check(&invalid, 100_000),
        Verdict::Inconclusive { .. }
    ));
}

#[test]
fn replay_saved_business_history() {
    if let Ok(path) = std::env::var("KLOG_HISTORY_REPLAY") {
        let calls: Vec<Call> = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        valid(&calls);
    } else {
        let calls = vec![
            call(1, 2, append(), Observation::Applied(Reply::Append(9))),
            call(3, 4, Operation::ReadLogs, Observation::Logs(vec![log(9)])),
        ];
        let bytes = serde_json::to_vec(&calls).unwrap();
        valid(&serde_json::from_slice::<Vec<Call>>(&bytes).unwrap());
    }
}

#[test]
fn checker_requires_recorded_request_facts_to_match_projection() {
    let mut original = call(1, 2, append(), Observation::Applied(Reply::Append(7)));
    original.wire = serde_json::json!({"method":"klog.log.append", "params":{"request_id":"request", "message":"message", "timestamp":7, "node_id":9}});
    valid(&[original.clone()]);
    original.wire["params"]["message"] = "changed".into();
    assert!(matches!(
        check(&[original.clone()], 100_000),
        Verdict::Inconclusive { .. }
    ));
    original.wire["params"]["message"] = "message".into();
    original.wire["params"]["timestamp"] = 8.into();
    assert!(matches!(
        check(&[original], 100_000),
        Verdict::Inconclusive { .. }
    ));
}
