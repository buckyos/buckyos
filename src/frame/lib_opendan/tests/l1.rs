//! L1 / L2: file primitives, locks, session directory, inputs, registry,
//! activity view, runtime binding.

mod common;

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use common::*;
use libopendan::channel::{DirMsgQueue, InputSource};
use libopendan::lock::{Acquire, FileLock, Lease};
use libopendan::protocol::*;
use libopendan::runner::history::{build_history, read_window, HistoryShape, Summarizer};
use libopendan::runner::{drive, DriveResult, StopWhen};
use libopendan::state::AgentStateClient;
use libopendan::{fsutil, SessionDir};
use serde_json::json;

fn holder(tag: &str) -> HolderInfo {
    HolderInfo {
        runner_id: format!("rn-{tag}"),
        principal: APP.into(),
        host: None,
        pid: std::process::id(),
        runtime_id: None,
    }
}

#[cfg(unix)]
fn inode(p: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).unwrap().ino()
}

#[test]
fn lease_epoch_monotonic_and_lock_file_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("lease.json");
    let mut epochs = Vec::new();
    #[cfg(unix)]
    let mut ino = None;
    for i in 0..3 {
        let Acquire::Acquired(l) = Lease::acquire("session:x", &p, holder(&i.to_string())).unwrap()
        else {
            panic!()
        };
        // Second acquisition while held (another descriptor) is busy.
        match Lease::acquire("session:x", &p, holder("other")).unwrap() {
            Acquire::Busy(Some(info)) => assert_eq!(info.epoch, l.epoch()),
            Acquire::Busy(None) if cfg!(windows) => {}
            _ => panic!("expected busy with holder info"),
        }
        epochs.push(l.epoch());
        #[cfg(unix)]
        {
            let now = inode(&p);
            assert_eq!(*ino.get_or_insert(now), now, "lock file replaced");
        }
        l.release();
        let info: LockInfo = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        assert!(info.released_at_ms.is_some());
    }
    assert_eq!(epochs, vec![1, 2, 3]);
}

#[test]
fn distinct_locks_remain_valid_after_rewriting() {
    let dir = tempfile::tempdir().unwrap();
    let first = FileLock::try_acquire(&dir.path().join("first.lock")).unwrap().unwrap();
    let second = FileLock::try_acquire(&dir.path().join("second.lock")).unwrap().unwrap();
    first.rewrite(b"first holder").unwrap();
    second.rewrite(b"second holder with different length").unwrap();
    assert!(first.still_valid());
    assert!(second.still_valid());
    assert!(FileLock::try_acquire(first.path()).unwrap().is_none());
    assert!(FileLock::try_acquire(second.path()).unwrap().is_none());
}

#[test]
fn replaced_lock_is_detected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("held.lock");
    let lock = FileLock::try_acquire(&path).unwrap().unwrap();
    std::fs::rename(&path, dir.path().join("previous.lock")).unwrap();
    std::fs::write(&path, b"replacement").unwrap();
    assert!(!lock.still_valid());
    assert!(FileLock::try_acquire(&path).unwrap().is_some());
}

#[test]
fn lock_child_process_does_not_inherit_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("lease.json");
    let Acquire::Acquired(l) = Lease::acquire("session:x", &p, holder("a")).unwrap() else {
        panic!()
    };
    // A long-lived child started while the lock is held (like shell).
    let mut child = Command::new("sleep").arg("5").spawn().unwrap();
    drop(l);
    // The lock is free although the child still runs (CLOEXEC).
    let again = FileLock::try_acquire(&p).unwrap();
    assert!(again.is_some(), "child inherited the flock");
    let _ = child.kill();
    let _ = child.wait();
}

/// Child entry: hold a lease until killed.
#[test]
fn lock_holder_child() {
    let Ok(p) = std::env::var("LIBOPENDAN_TEST_LOCK") else {
        return;
    };
    let Acquire::Acquired(_l) =
        Lease::acquire("session:x", Path::new(&p), holder("child")).unwrap()
    else {
        panic!("child could not lock")
    };
    std::thread::sleep(Duration::from_secs(60));
}

#[test]
fn kill_9_of_holder_releases_the_lease_immediately() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("lease.json");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "lock_holder_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("LIBOPENDAN_TEST_LOCK", &p)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    loop {
        if cfg!(windows) && FileLock::try_acquire(&p).unwrap().is_none() {
            break;
        }
        if let Some(info) = libopendan::lock::read_holder_info(&p) {
            if info.holder.runner_id == "rn-child" {
                break;
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "child never locked"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(matches!(
        Lease::acquire("session:x", &p, holder("p")).unwrap(),
        Acquire::Busy(_)
    ));
    child.kill().unwrap();
    let _ = child.wait();
    let Acquire::Acquired(l) = Lease::acquire("session:x", &p, holder("p")).unwrap() else {
        panic!("lock not released by kill -9")
    };
    assert_eq!(l.epoch(), 2);
}

#[tokio::test]
async fn worklog_turn_pages_preserve_boundaries_and_live_catchup() {
    let env = Env::new();
    let sd = env.create_work(work_spec("paged history")).await;
    let Acquire::Acquired(lease) = sd.acquire(holder("pages")).unwrap() else { panic!() };
    let mut session = sd.load(&lease).unwrap();
    let body = |turn, i| WorklogBody::UserMessage {
        run_id: format!("r-{turn}"), turn, content: format!("message-{i}"), brief: None,
    };
    session.append_worklog(&lease, (0..120).map(|i| body(1, i)).collect()).unwrap();
    let first_end = session.worklog_end();
    session.append_worklog(&lease, (0..2100).map(|i| body(2, i)).collect()).unwrap();
    session.commit_state(&lease).unwrap();
    let end = session.worklog_end();
    session.append_worklog(&lease, vec![body(3, 0)]).unwrap();
    let log = sd.worklog();
    let mut cursor = None;
    let mut seen = Vec::new();
    loop {
        let page = log.page(end, Some(1), cursor, None, 50).unwrap();
        assert!(page.entries.iter().all(|e| e.body.turn() == Some(1)));
        assert!(page.entries.windows(2).all(|w| w[0].seq < w[1].seq));
        seen.extend(page.entries.into_iter().map(|e| e.seq));
        cursor = page.next_before;
        if cursor.is_none() { break; }
    }
    seen.sort();
    assert_eq!(seen.len(), 120);
    assert!(seen.windows(2).all(|w| w[0] + 1 == w[1]));
    let mut after = first_end;
    let mut count = 0;
    while after < end {
        let page = log.page(end, Some(2), None, Some(after), 50).unwrap();
        assert!(page.next_after > after);
        assert!(page.entries.iter().all(|e| e.body.turn() == Some(2)));
        count += page.entries.len();
        after = page.next_after;
    }
    assert_eq!(count, 2100);
    assert!(log.page(end, Some(3), None, None, 50).unwrap().entries.is_empty());
    assert!(log.page(end, Some(1), Some(end + 1), None, 50).is_err());
    assert!(log.page(end, Some(1), Some(first_end - 1), None, 50).is_err());
    assert!(log.page(end, Some(1), Some(end), Some(0), 50).is_err());
    assert!(log.page(end, Some(1), None, None, 0).is_err());
}

/// Without a Turn the pages are the whole session in commit order: across
/// Turns, records without a Turn included (TODO messagehub-worksession-ui
/// §3.8).
#[tokio::test]
async fn worklog_pages_without_a_turn_are_the_whole_session() {
    let env = Env::new();
    let sd = env.create_work(work_spec("continuous history")).await;
    let Acquire::Acquired(lease) = sd.acquire(holder("pages")).unwrap() else { panic!() };
    let mut session = sd.load(&lease).unwrap();
    let body = |turn, i| WorklogBody::UserMessage {
        run_id: format!("r-{turn}"), turn, content: format!("message-{i}"), brief: None,
    };
    let control = || WorklogBody::ControlApplied {
        input: InputRef { src: "ctl".into(), index: 1, key: String::new(), kind: "control".into() },
        command: "pause".into(), detail: serde_json::json!({ "applied": true }),
    };
    let mut bodies: Vec<WorklogBody> = (0..30).map(|i| body(1, i)).collect();
    bodies.push(control());
    bodies.extend((0..40).map(|i| body(2, i)));
    bodies.push(control());
    bodies.extend((0..30).map(|i| body(3, i)));
    session.append_worklog(&lease, bodies).unwrap();
    session.commit_state(&lease).unwrap();
    let end = session.worklog_end();
    let total = sd.worklog().read_range(0, end).unwrap().len();
    let log = sd.worklog();
    let mut cursor = None;
    let mut seen = Vec::new();
    loop {
        let page = log.page(end, None, cursor, None, 25).unwrap();
        assert_eq!(page.next_after, end);
        seen.splice(0..0, page.entries.into_iter().map(|e| (e.seq, e.body.turn())));
        cursor = page.next_before;
        if cursor.is_none() { break; }
    }
    assert_eq!(seen.len(), total);
    assert!(seen.windows(2).all(|w| w[0].0 + 1 == w[1].0), "contiguous across Turns");
    assert_eq!(seen.iter().filter(|(_, t)| t.is_none()).count(), total - 100);
    assert!(seen.iter().any(|(_, t)| *t == Some(1)) && seen.iter().any(|(_, t)| *t == Some(3)));
    // Forward from the start: the same records.
    let mut after = 0;
    let mut count = 0;
    while after < end {
        let page = log.page(end, None, None, Some(after), 40).unwrap();
        count += page.entries.len();
        after = page.next_after;
    }
    assert_eq!(count, total);
}

#[tokio::test]
async fn worklog_reverse_read_is_bounded_by_the_start_point() {
    let env = Env::new();
    let sd = env.create_work(work_spec("big history")).await;
    let lease = match sd.acquire(holder("w")).unwrap() {
        Acquire::Acquired(l) => l,
        _ => panic!(),
    };
    let mut s = sd.load(&lease).unwrap();
    let body = "x".repeat(900);
    let mut offsets = Vec::new();
    for i in 0..4000u64 {
        offsets.push(s.worklog_end());
        s.append_worklog(
            &lease,
            vec![WorklogBody::UserMessage {
                run_id: "r".into(),
                turn: i,
                content: format!("{i}:{body}"),
                brief: None,
            }],
        )
        .unwrap();
    }
    s.commit_state(&lease).unwrap();
    let size = fsutil::file_len(sd.worklog().path()).unwrap();
    assert!(size > 3_500_000);
    // Summary start near the end: only the tail is read.
    let start_idx = 3990usize;
    let mut sm = s.summary().unwrap();
    sm.history_summary = "earlier work".into();
    sm.start_offset = offsets[start_idx];
    sm.start_seq = start_idx as u64 + 2;
    s.write_summary(&lease, &sm).unwrap();
    let w = read_window(&s, &sm, HistoryShape::Native, Some(1_000_000)).unwrap();
    assert!(w.reached_start);
    assert_eq!(w.messages.len(), 4000 - start_idx);
    assert!(w.bytes_read <= 2 * 64 * 1024, "read {} bytes", w.bytes_read);
    // Uncommitted tail is truncated on the next load.
    s.append_worklog(
        &lease,
        vec![WorklogBody::Compaction {
            summary_start_seq: 1,
            made_by: "x".into(),
        }],
    )
    .unwrap();
    drop(s);
    let mut s2 = sd.load(&lease).unwrap();
    assert!(s2.truncate_uncommitted(&lease).unwrap());
    assert_eq!(fsutil::file_len(sd.worklog().path()).unwrap(), size);
}

/// Summary model: the number of rounds it was given.
struct FakeSummarizer;

#[async_trait]
impl llm_context::deps::LlmClient for FakeSummarizer {
    async fn infer(
        &self,
        req: llm_context::deps::LlmInferenceRequest,
    ) -> Result<buckyos_api::AiResponse, llm_context::error::LLMComputeError> {
        let prompt = req.messages[1].text_content();
        Ok(text(
            &json!({ "summary": format!("{} rounds", prompt.matches("### round").count()) })
                .to_string(),
        ))
    }
}

#[tokio::test]
async fn budget_exhaustion_compacts_without_gap() {
    let env = Env::new();
    let sd = env.create_work(work_spec("x")).await;
    let lease = match sd.acquire(holder("w")).unwrap() {
        Acquire::Acquired(l) => l,
        _ => panic!(),
    };
    let mut s = sd.load(&lease).unwrap();
    for i in 0..200u64 {
        s.append_worklog(
            &lease,
            vec![
                WorklogBody::UserMessage {
                    run_id: "r".into(),
                    turn: i,
                    content: format!("message {i} {}", "y".repeat(200)),
                    brief: None,
                },
                WorklogBody::AssistantMessage {
                    run_id: "r".into(),
                    turn: i,
                    assistant: format!("answer {i} {}", "z".repeat(200)),
                    tool_calls: Vec::new(),
                },
            ],
        )
        .unwrap();
    }
    s.commit_state(&lease).unwrap();
    let summarizer = Summarizer {
        llm: Arc::new(FakeSummarizer),
        model: "llm.summarize".into(),
    };
    let budget = 12_000;
    let history = build_history(&mut s, &lease, Some(&summarizer), HistoryShape::Native, budget)
        .await
        .unwrap();
    assert!(libopendan::runner::history::estimate(&history) <= u64::from(budget));
    let sm = sd.summary_opt().unwrap().expect("summary.json written");
    assert!(sm.history_summary.ends_with("rounds"), "{}", sm.history_summary);
    // Head (the opening request; its answer is summarized, prompt review
    // TODO C-2), the summary block, the raw tail.
    assert!(history[0].text_content().starts_with("message 0 "));
    assert!(history[1].text_content().starts_with("<history_summary>"));
    assert!(history[2].text_content().starts_with("message "));
    assert!(history.last().unwrap().text_content().starts_with("answer 199 "));
    assert!(sm.head_end_offset > 0 && sm.head_end_offset < sm.start_offset);
    // No gap: the raw records after the start point are exactly the tail.
    let w = read_window(&s, &sm, HistoryShape::Native, None).unwrap();
    assert!(w.reached_start);
    assert_eq!(w.oldest_offset, Some(sm.start_offset));
    assert_eq!(w.messages[..], history[2..]);
    // Rebuilt from summary.json the same history, without a new compaction.
    let again = build_history(&mut s, &lease, Some(&summarizer), HistoryShape::Native, budget)
        .await
        .unwrap();
    assert_eq!(again, history);
    let wl = read_worklog(&sd);
    assert_eq!(wl.last().unwrap().body.kind(), "compaction");
    assert_eq!(wl.iter().filter(|e| e.body.kind() == "compaction").count(), 1);
}

/// Summary model that is down.
struct DownSummarizer;

#[async_trait]
impl llm_context::deps::LlmClient for DownSummarizer {
    async fn infer(
        &self,
        _req: llm_context::deps::LlmInferenceRequest,
    ) -> Result<buckyos_api::AiResponse, llm_context::error::LLMComputeError> {
        Err(llm_context::error::LLMComputeError::OutputParse(
            "compress: summarizer returned empty text".into(),
        ))
    }
}

#[tokio::test]
async fn failed_summary_clips_older_tool_results_without_a_summary() {
    let env = Env::new();
    let sd = env.create_work(work_spec("x")).await;
    let lease = match sd.acquire(holder("w")).unwrap() {
        Acquire::Acquired(l) => l,
        _ => panic!(),
    };
    let mut s = sd.load(&lease).unwrap();
    let mut entries = vec![WorklogBody::UserMessage {
        run_id: "r".into(),
        turn: 1,
        content: "find the group".into(),
        brief: None,
    }];
    for i in 0..6 {
        let call_id = format!("c{i}");
        entries.push(WorklogBody::AssistantMessage {
            run_id: "r".into(),
            turn: 1,
            assistant: String::new(),
            tool_calls: vec![ActionEntry {
                call_id: call_id.clone(),
                tool: "shell".into(),
                args: json!({ "command": format!("step {i}") }),
                effect: "unknown".into(),
                intent: None,
            }],
        });
        entries.push(WorklogBody::ActionResult {
            run_id: "r".into(),
            turn: 1,
            call_id,
            status: "ok".into(),
            // A binary file read as text.
            result: if i == 2 { "\u{fffd}".repeat(60_000) } else { format!("out {i}") },
            meta: Default::default(),
        });
    }
    entries.push(WorklogBody::AssistantMessage {
        run_id: "r".into(),
        turn: 1,
        assistant: "found it".into(),
        tool_calls: Vec::new(),
    });
    s.append_worklog(&lease, entries).unwrap();
    s.commit_state(&lease).unwrap();
    let summarizer = Summarizer {
        llm: Arc::new(DownSummarizer),
        model: "llm.summarize".into(),
    };
    let budget = 6_000;
    let history = build_history(&mut s, &lease, Some(&summarizer), HistoryShape::Native, budget)
        .await
        .unwrap();
    assert!(libopendan::runner::history::estimate(&history) <= u64::from(budget));
    let all = serde_json::to_string(&history).unwrap();
    assert!(all.contains("more characters omitted"), "{all}");
    assert!(all.contains("out 5") && all.contains("found it"), "{all}");
    assert!(sd.summary_opt().unwrap().is_none(), "nothing kept");
    assert!(read_worklog(&sd).iter().all(|e| e.body.kind() != "compaction"));
}

/// A worklog of `rounds` tool rounds; every result is long, has a title and
/// a summary, and round 3 reads `notes.md` (dedup key), repeated by the
/// last round.
fn rounds_worklog(rounds: usize) -> Vec<WorklogBody> {
    let mut entries = vec![WorklogBody::UserMessage {
        run_id: "r".into(),
        turn: 1,
        content: "go".into(),
        brief: None,
    }];
    for i in 0..rounds {
        let call_id = format!("c{i}");
        entries.push(WorklogBody::AssistantMessage {
            run_id: "r".into(),
            turn: 1 + i as u64 / 10,
            assistant: format!("round {i}"),
            tool_calls: vec![ActionEntry {
                call_id: call_id.clone(),
                tool: "read".into(),
                args: json!({ "uri": format!("f{i}") }),
                effect: "read_only".into(),
                intent: (i == 2).then(|| "find the release date".to_string()),
            }],
        });
        let last = i + 1 == rounds;
        entries.push(WorklogBody::ActionResult {
            run_id: "r".into(),
            turn: 1 + i as u64 / 10,
            call_id,
            status: "ok".into(),
            result: if last {
                "`notes.md` is unchanged; same as the result of call c3 above.".into()
            } else {
                // About a 40-line read; a shortened one keeps a bounded opening.
                format!("BODY{i} {}\n{}", "x".repeat(20), "y".repeat(3000))
            },
            meta: ResultMeta {
                title: format!("read f{i} => success"),
                summary: format!("f{i}: shown lines 1–40 of 40"),
                dedup_key: (i == 3 || last).then(|| "read:/w/notes.md#1-40::d".to_string()),
                hint_once_keys: if i == 1 { vec!["read.paging".into()] } else { Vec::new() },
                dedup_of: last.then(|| "c3".to_string()),
            },
        });
    }
    entries.push(WorklogBody::AssistantMessage {
        run_id: "r".into(),
        turn: 1 + rounds as u64 / 10,
        assistant: "done".into(),
        tool_calls: Vec::new(),
    });
    entries
}

fn tool_texts(history: &[buckyos_api::AiMessage]) -> Vec<String> {
    history
        .iter()
        .flat_map(|m| m.content.iter())
        .filter_map(|c| match c {
            buckyos_api::AiContent::ToolResult { content, .. } => content.iter().find_map(|x| x.text_str().map(str::to_string)),
            _ => None,
        })
        .collect()
}

/// Prompt mechanics TODO C1, D1: a history is rebuilt as it was shown while
/// the provider's cache holds it; after the cache is gone, or when it has to
/// be compressed, older results are shown by position — and a history that
/// fits that way is not summarized.
#[tokio::test]
async fn older_results_are_shown_by_position_only_when_the_cache_is_gone_or_it_is_compressed() {
    use libopendan::runner::history::{build_history_for, estimate, FULL_ROUNDS, SUMMARY_ROUNDS};
    let env = Env::new();
    let sd = env.create_work(work_spec("x")).await;
    let lease = match sd.acquire(holder("w")).unwrap() {
        Acquire::Acquired(l) => l,
        _ => panic!(),
    };
    let mut s = sd.load(&lease).unwrap();
    s.append_worklog(&lease, rounds_worklog(30)).unwrap();
    s.commit_state(&lease).unwrap();
    let summarizer = Summarizer {
        llm: Arc::new(DownSummarizer),
        model: "llm.summarize".into(),
    };
    let warm = build_history_for(&mut s, &lease, Some(&summarizer), HistoryShape::Native, 1_000_000, false)
        .await
        .unwrap();
    let texts = tool_texts(&warm.messages);
    assert_eq!(texts.len(), 30);
    assert!(texts[..29].iter().all(|t| t.starts_with("BODY")), "warm: as shown");
    assert!(texts[29].contains("same as the result of call c3"));
    assert_eq!(warm.shown.keys().collect::<Vec<_>>(), ["c1", "c3"]);

    let cold = build_history_for(&mut s, &lease, Some(&summarizer), HistoryShape::Native, 1_000_000, true)
        .await
        .unwrap();
    let texts = tool_texts(&cold.messages);
    let full = FULL_ROUNDS as usize;
    let summary = SUMMARY_ROUNDS as usize;
    for (i, t) in texts.iter().enumerate() {
        let distance = 29 - i;
        if i == 29 {
            // The repeat of a result no longer shown in full shows it.
            assert!(t.starts_with("BODY3 "), "{t}");
        } else if distance < full {
            assert!(t.starts_with(&format!("BODY{i} ")), "{i}: {t}");
        } else if distance < full + summary {
            // What was called, its status summary, then the opening of what it showed.
            let opening = format!("read f{i} => success\nf{i}: shown lines 1–40 of 40\nBODY{i} {}\n", "x".repeat(20));
            assert!(t.starts_with(&opening), "{i}: {t}");
            assert!(t.contains("…\n[shortened; the full result: `agent-session read-session"), "{i}: {t}");
        } else {
            // What was called and why, and the first line it showed (prompt review TODO P1-1).
            let why = if i == 2 { " — intent: find the release date" } else { "" };
            let first = format!("read f{i} => success{why}\n→ BODY{i} {}\n[shortened;", "x".repeat(20));
            assert!(t.starts_with(&first), "{i}: {t}");
            assert!(t.ends_with(&format!("--turn {}`]", 1 + i / 10)), "{i}: {t}");
        }
    }
    assert!(estimate(&cold.messages) * 2 < estimate(&warm.messages), "tokens drop");
    // c3 and c1 are no longer shown in full; the last call shows c3's content.
    assert_eq!(cold.shown.keys().collect::<Vec<_>>(), ["c29"]);
    assert_eq!(cold.shown["c29"].dedup_key.as_deref(), Some("read:/w/notes.md#1-40::d"));
    let again = build_history_for(&mut s, &lease, Some(&summarizer), HistoryShape::Native, 1_000_000, true)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_string(&again.messages).unwrap(),
        serde_json::to_string(&cold.messages).unwrap(),
        "the same worklog rebuilds the same"
    );

    // Over the budget: shown by position first, and that fits without a
    // summary (the summarizer is down).
    let budget = (estimate(&cold.messages) + 100) as u32;
    assert!(estimate(&warm.messages) > u64::from(budget));
    let compressed = build_history_for(&mut s, &lease, Some(&summarizer), HistoryShape::Native, budget, false)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_string(&compressed.messages).unwrap(),
        serde_json::to_string(&cold.messages).unwrap()
    );
    assert!(compressed.report.is_none(), "no summary call");
    assert!(sd.summary_opt().unwrap().is_none());
}

/// A returned sub context's result shows once (prompt review TODO P1-2b): in
/// its caller's hand-over when that follows, else on its outcome line.
#[tokio::test]
async fn a_returned_sub_contexts_result_shows_once() {
    use libopendan::runner::history::build_history_for;
    let env = Env::new();
    let sd = env.create_work(work_spec("x")).await;
    let lease = match sd.acquire(holder("w")).unwrap() {
        Acquire::Acquired(l) => l,
        _ => panic!(),
    };
    let user = |run: &str, content: &str| WorklogBody::UserMessage {
        run_id: run.into(),
        turn: 1,
        content: content.into(),
        brief: None,
    };
    let outcome = |run: &str, kind: &str, next: Option<&str>, report: Option<&str>| WorklogBody::Outcome {
        run_id: run.into(),
        turn: 1,
        kind: kind.into(),
        next_behavior: next.map(str::to_string),
        report: report.map(str::to_string),
        error: None,
        call_id: None,
    };
    let said = |run: &str, text: &str| WorklogBody::AssistantMessage {
        run_id: run.into(),
        turn: 1,
        assistant: text.into(),
        tool_calls: Vec::new(),
    };
    let mut s = sd.load(&lease).unwrap();
    s.append_worklog(
        &lease,
        vec![
            user("r1", "go"),
            outcome("r1", "suspended", Some("analyze_intent"), None),
            user("r2", "analyze"),
            said("r2", "ANALYSIS"),
            outcome("r2", "process_done", None, Some("RESULT-ONE")),
            user("r1", "<context_switch to=\"chat_route\"/>\n<process_result behavior=\"analyze_intent\" status=\"ok\">RESULT-ONE</process_result>"),
            said("r1", "routed"),
            outcome("r1", "suspended", Some("analyze_intent"), None),
            user("r3", "analyze again"),
            said("r3", "ANALYSIS"),
            outcome("r3", "process_done", None, Some("RESULT-TWO")),
            said("r1", "the caller goes on"),
            WorklogBody::Outcome {
                run_id: "r1".into(),
                turn: 1,
                kind: "error".into(),
                next_behavior: None,
                report: None,
                error: Some("provider_unavailable: 402 Payment Required: credits exhausted".into()),
                call_id: None,
            },
            user("r4", "继续"),
        ],
    )
    .unwrap();
    s.commit_state(&lease).unwrap();
    let h = build_history_for(&mut s, &lease, None, HistoryShape::Native, 1_000_000, false)
        .await
        .unwrap();
    let all: String = h
        .messages
        .iter()
        .map(|m| m.text_content())
        .collect::<Vec<_>>()
        .join("\n---\n");
    assert_eq!(all.matches("RESULT-ONE").count(), 1, "{all}");
    assert!(all.contains("[outcome suspended → analyze_intent]\n[outcome process_done]"), "{all}");
    assert!(all.contains("[outcome process_done] RESULT-TWO"), "no hand-over: the outcome line keeps it\n{all}");
    // An error says why (prompt review TODO P1-8).
    assert!(all.contains("[outcome error: provider_unavailable: 402 Payment Required: credits exhausted]"), "{all}");
}

/// Worklog entries of a history test (one Turn).
mod wl {
    use super::*;

    pub fn user(run: &str, content: &str) -> WorklogBody {
        WorklogBody::UserMessage { run_id: run.into(), turn: 1, content: content.into(), brief: None }
    }
    pub fn said(run: &str, text: &str) -> WorklogBody {
        WorklogBody::AssistantMessage { run_id: run.into(), turn: 1, assistant: text.into(), tool_calls: Vec::new() }
    }
    pub fn calls(run: &str, call_id: &str) -> WorklogBody {
        WorklogBody::AssistantMessage {
            run_id: run.into(),
            turn: 1,
            assistant: String::new(),
            tool_calls: vec![ActionEntry {
                call_id: call_id.into(),
                tool: "try_analyze_user_intent".into(),
                args: json!({ "request": "plan the trip" }),
                effect: "unknown".into(),
                intent: None,
            }],
        }
    }
    pub fn result(run: &str, call_id: &str, status: &str, text: &str) -> WorklogBody {
        WorklogBody::ActionResult {
            run_id: run.into(),
            turn: 1,
            call_id: call_id.into(),
            status: status.into(),
            result: text.into(),
            meta: ResultMeta::default(),
        }
    }
    pub fn outcome(run: &str, kind: &str, next: Option<&str>, report: Option<&str>, call_id: Option<&str>) -> WorklogBody {
        WorklogBody::Outcome {
            run_id: run.into(),
            turn: 1,
            kind: kind.into(),
            next_behavior: next.map(str::to_string),
            report: report.map(str::to_string),
            error: None,
            call_id: call_id.map(str::to_string),
        }
    }
    pub const REPAIR: &str = "Your reply does not meet the required format: invalid JSON.\nThe schema: {}";

    /// The session history rebuilt from `entries` (native shape).
    pub async fn rebuilt(env: &Env, entries: Vec<WorklogBody>) -> Vec<buckyos_api::AiMessage> {
        use libopendan::runner::history::build_history_for;
        let sd = env.create_work(work_spec("x")).await;
        let lease = match sd.acquire(holder("w")).unwrap() {
            Acquire::Acquired(l) => l,
            _ => panic!(),
        };
        let mut s = sd.load(&lease).unwrap();
        s.append_worklog(&lease, entries).unwrap();
        s.commit_state(&lease).unwrap();
        build_history_for(&mut s, &lease, None, HistoryShape::Native, 1_000_000, false)
            .await
            .unwrap()
            .messages
    }
}

/// A sub context a tool call ran is, to its caller, that call and its
/// result: no placeholder, no outcome lines, no hand-over (tool-triggered
/// sub call TODO V3).
#[tokio::test]
async fn a_tool_triggered_sub_call_rebuilds_as_one_call_and_its_result() {
    use buckyos_api::{AiContent, AiRole};
    use wl::*;
    let env = Env::new();
    let messages = rebuilt(
        &env,
        vec![
            user("r1", "plan my trip"),
            calls("r1", "f1"),
            result("r1", "f1", "ok", "This call runs as sub context `analyze_intent`, from here on; its instructions follow."),
            outcome("r1", "suspended", Some("analyze_intent"), None, Some("f1")),
            user("r2", "<intent_analysis>…</intent_analysis>\n<sub_task mode=\"fork\">plan the trip</sub_task>"),
            said("r2", "CHILD-ONLY"),
            outcome("r2", "process_done", None, Some("RESULT"), Some("f1")),
            result("r1", "f1", "ok", "RESULT\n<clarifications>\n</clarifications>"),
            said("r1", "the reply"),
        ],
    )
    .await;
    let at = messages.iter().position(|m| m.role == AiRole::Assistant).unwrap();
    let roles: Vec<AiRole> = messages[at..].iter().map(|m| m.role.clone()).collect();
    assert_eq!(roles, vec![AiRole::Assistant, AiRole::Tool, AiRole::Assistant], "{messages:?}");
    let AiContent::ToolResult { call_id, content, is_error } = &messages[at + 1].content[0] else {
        panic!("{messages:?}");
    };
    assert_eq!((call_id.as_str(), *is_error), ("f1", false));
    assert!(content[0].text_str().unwrap().starts_with("RESULT\n<clarifications>"));
    assert_eq!(messages[at + 2].text_content(), "the reply");
    let all: String = messages.iter().map(|m| m.text_content()).collect::<Vec<_>>().join("\n");
    for gone in ["[outcome", "runs as sub context", "CHILD-ONLY"] {
        assert!(!all.contains(gone), "{gone}:\n{all}");
    }
}

/// A reply a hand-over dropped (never delivered) and replies that failed
/// their format check do not come back in later runs; a stored record
/// without `call_id` keeps its outcome lines (tool-triggered sub call TODO
/// V7, V8, §7 Q1).
#[tokio::test]
async fn dropped_and_rejected_replies_stay_out_of_the_rebuilt_history() {
    use wl::*;
    let env = Env::new();
    let mut failed = outcome("r3", "error", None, None, None);
    if let WorklogBody::Outcome { error, .. } = &mut failed {
        *error = Some("output_format: invalid JSON".into());
    }
    let messages = rebuilt(
        &env,
        vec![
            user("r1", "plan my trip"),
            calls("r1", "f1"),
            result("r1", "f1", "ok", "Sub context `analyze_intent` is registered."),
            said("r1", "PHANTOM reply"),
            outcome("r1", "suspended", Some("analyze_intent"), None, None),
            user("r2", "<sub_task mode=\"fork\">plan the trip</sub_task>"),
            said("r2", "CHILD-ONLY"),
            outcome("r2", "process_done", None, Some("RESULT"), None),
            user("r1", "<context_switch to=\"chat_route\"/>\n<process_result behavior=\"analyze_intent\" status=\"ok\" call_id=\"f1\">RESULT</process_result>"),
            said("r1", "BAD-1 reply"),
            user("r1", REPAIR),
            said("r1", "GOOD reply"),
            user("r3", "and the hotel?"),
            said("r3", "BAD-2 reply"),
            user("r3", REPAIR),
            said("r3", "BAD-3 reply"),
            failed,
        ],
    )
    .await;
    let all: String = messages.iter().map(|m| m.text_content()).collect::<Vec<_>>().join("\n---\n");
    for gone in ["PHANTOM", "BAD-1", "BAD-2", "does not meet", "CHILD-ONLY"] {
        assert!(!all.contains(gone), "{gone}:\n{all}");
    }
    for kept in ["GOOD reply", "BAD-3 reply", "[outcome error: output_format: invalid JSON]", "[outcome suspended → analyze_intent]"] {
        assert!(all.contains(kept), "{kept}:\n{all}");
    }
    assert_eq!(all.matches("RESULT").count(), 1, "{all}");
}

async fn kmsg_rules(client: Arc<buckyos_api::msg_queue::MsgQueueClient>) {
    use libopendan::channel::kmsg::*;
    // create / subscribe twice: "already exists" is success.
    let q1 = ensure_queue(&client, "opendan.session.s1", "app2", "alice")
        .await
        .unwrap();
    let q2 = ensure_queue(&client, "opendan.session.s1", "app2", "alice")
        .await
        .unwrap();
    assert_eq!(q1, q2);
    for _ in 0..2 {
        ensure_subscription(
            &client,
            &q1,
            "opendan.jarvis.s1",
            "alice",
            "app2",
            buckyos_api::msg_queue::SubPosition::Earliest,
        )
        .await
        .unwrap();
    }
    for i in 1..=5 {
        post_to_queue(
            &client,
            &q1,
            &msg(format!("m{i}")),
        )
        .await
        .unwrap();
    }
    let input = KmsgInput::new("q", &q1, "opendan.jarvis.s1", APP, client.clone());
    let mut p = SourceProgress::default();
    let got = input.fetch(&p, 100).await.unwrap();
    assert_eq!(
        got.iter().map(|m| m.index).collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5]
    );
    // Selective consumption: 1,2,4 consumed → ack stays at 2, 3 is kept.
    p.mark(1);
    p.mark(2);
    p.mark(4);
    assert_eq!(p.acked_index, 2);
    let left = input.fetch(&p, 100).await.unwrap();
    assert_eq!(left.iter().map(|m| m.index).collect::<Vec<_>>(), vec![3, 5]);
    input.confirm(&p).await.unwrap();
    p.mark(3);
    assert_eq!(p.acked_index, 4, "contiguous prefix folds consumed_above");
    input.confirm(&p).await.unwrap();
    // The ack never moves back: marking lower indexes is a no-op.
    p.mark(1);
    assert_eq!(p.acked_index, 4);
    // Producer / consumer queue: what is acknowledged is gone, the rest
    // keeps its index.
    let first = input.first_available().await.unwrap();
    assert_eq!(first, Some(5));
    let stats = client.get_queue_stats(&q1).await.unwrap();
    assert_eq!((stats.message_count, stats.last_index), (1, 5));
    assert_eq!(
        input.fetch(&p, 100).await.unwrap().iter().map(|m| m.index).collect::<Vec<_>>(),
        vec![5]
    );
}

#[tokio::test]
async fn kmsg_rules_hold_for_dir_queue() {
    let dir = tempfile::tempdir().unwrap();
    kmsg_rules(Arc::new(DirMsgQueue::client(dir.path()).unwrap())).await;
}

#[tokio::test]
async fn kmsg_rules_hold_for_real_kmsg_handler() {
    // The sled implementation of the kmsg service, in process.
    let dir = tempfile::tempdir().unwrap();
    let h = kmsg::sled_msg_queue::SledMsgQueue::new_in_dir(dir.path()).unwrap();
    let client = buckyos_api::msg_queue::MsgQueueClient::new_in_process(Box::new(h));
    kmsg_rules(Arc::new(client)).await;
}

#[tokio::test]
async fn lost_subscription_is_recreated_at_the_acked_position() {
    let dir = tempfile::tempdir().unwrap();
    let dq = DirMsgQueue::new(dir.path()).unwrap();
    let client = Arc::new(DirMsgQueue::client(dir.path()).unwrap());
    use libopendan::channel::kmsg::*;
    let q = ensure_queue(&client, "opendan.session.s", "app2", "alice")
        .await
        .unwrap();
    ensure_subscription(
        &client,
        &q,
        "sub-s",
        "alice",
        "app2",
        buckyos_api::msg_queue::SubPosition::Earliest,
    )
    .await
    .unwrap();
    for _ in 1..=3 {
        post_to_queue(&client, &q, &msg("m"))
            .await
            .unwrap();
    }
    let input = KmsgInput::new("q", &q, "sub-s", APP, client.clone());
    let mut p = SourceProgress::default();
    p.mark(1);
    p.mark(2);
    dq.forget_subscriptions().unwrap(); // kmsg restarted, cursors lost (D-09)
    input.confirm(&p).await.unwrap();
    assert_eq!(dq.cursor("sub-s"), Some(3), "re-subscribed At(acked + 1)");
}

#[tokio::test]
async fn session_moves_with_its_directory() {
    let env = Env::new();
    let sd = env.create_work(work_spec("x")).await;
    let other = env.root.join("moved");
    std::fs::create_dir_all(&other).unwrap();
    let new_path = other.join(sd.sid());
    std::fs::rename(sd.path(), &new_path).unwrap();
    let moved = SessionDir::open(&new_path).unwrap();
    // Not registered at the new place yet.
    let llm = ScriptedLlm::new(|_, _| text("done"));
    assert!(matches!(
        drive(&moved, &env.deps(llm.clone()), StopWhen::Idle).await,
        DriveResult::Unregistered
    ));
    let agent = env.agent();
    let lease = match moved.acquire(holder("m")).unwrap() {
        Acquire::Acquired(l) => l,
        _ => panic!(),
    };
    agent
        .sessions()
        .update_location(&lease, moved.sid(), &new_path.canonicalize().unwrap())
        .await
        .unwrap();
    drop(lease);
    assert!(drive(&moved, &env.deps(llm), StopWhen::Finished)
        .await
        .is_finished());
    // Nothing in the protocol files depends on the old location.
    let v = libopendan::read_session(agent.as_ref(), moved.sid(), true, true, 3)
        .await
        .unwrap();
    assert!(v.state.unwrap().is_finished());
}

#[tokio::test]
async fn registry_verify_marks_unreachable_without_deleting() {
    let env = Env::new();
    let sd = env.create_work(work_spec("x")).await;
    std::fs::remove_dir_all(sd.path()).unwrap();
    let agent = env.agent();
    let marked = agent.sessions().verify().await.unwrap();
    assert_eq!(marked, vec![sd.sid().to_string()]);
    let e = agent.sessions().lookup(sd.sid()).await.unwrap().unwrap();
    assert!(e.unreachable);
}

#[tokio::test]
async fn create_session_is_idempotent_per_creator_and_key() {
    let env = Env::new();
    let mut spec = work_spec("idem");
    spec.idempotency_key = Some("req-1".into());
    let a = env.create_work(spec.clone()).await;
    let b = env.create_work(spec.clone()).await;
    assert_eq!(a.sid(), b.sid());
    assert_eq!(std::fs::read_dir(&env.app_dir).unwrap().count(), 1);
    let agent = env.agent();
    let ch = env.channels();
    let other = libopendan::create_session(
        &env.app_dir,
        spec,
        agent.as_ref(),
        "app:app3@alice",
        ch.as_ref(),
    )
    .await
    .unwrap();
    assert_ne!(other.sid(), a.sid());
    // An explicit sid that exists with another identity conflicts.
    let mut clash = work_spec("clash");
    clash.session_id = Some(a.sid().to_string());
    let err =
        libopendan::create_session(&env.app_dir, clash, agent.as_ref(), APP, ch.as_ref()).await;
    assert!(matches!(
        err,
        Err(libopendan::OpenDanError::SessionIdConflict(_))
    ));
}

#[tokio::test]
async fn missing_tool_or_runtime_mismatch_fails_before_inference() {
    let env = Env::new();
    let mut spec = work_spec("x");
    spec.runtime.requirement.tools = vec!["definitely-not-a-tool-xyz".into()];
    let sd = env.create_work(spec).await;
    let llm = ScriptedLlm::new(|_, _| text("never"));
    match drive(&sd, &env.deps(llm.clone()), StopWhen::Finished).await {
        DriveResult::BindFailed { error } => assert_eq!(error["kind"], json!("bind_failed")),
        r => panic!("{r:?}"),
    }
    assert_eq!(llm.count(), 0);
    assert!(sd.state().unwrap().last_error.is_some());
    // A bound session refuses another runtime id.
    let sd2 = env.create_work(work_spec("y")).await;
    assert!(drive(
        &sd2,
        &env.deps(ScriptedLlm::new(|_, _| text("ok"))),
        StopWhen::Finished
    )
    .await
    .is_finished());
    let sd3 = env.create_work(work_spec("z")).await;
    let lease = match sd3.acquire(holder("b")).unwrap() {
        Acquire::Acquired(l) => l,
        _ => panic!(),
    };
    fsutil::publish_noreplace_json(
        &sd3.file(BINDING_FILE),
        &Binding {
            schema: libopendan::runtime::BINDING_SCHEMA.into(),
            target: serde_json::Value::Null,
            runtime_id: "rt-other-host".into(),
            connector: "native".into(),
            workdir: sd3.path().display().to_string(),
            workspace: None,
            bound_at_ms: 0,
            bound_by: "x".into(),
        },
    )
    .unwrap();
    drop(lease);
    let llm = ScriptedLlm::new(|_, _| text("never"));
    match drive(&sd3, &env.deps(llm.clone()), StopWhen::Finished).await {
        DriveResult::BindFailed { error } => assert_eq!(error["kind"], json!("runtime_mismatch")),
        r => panic!("{r:?}"),
    }
    assert_eq!(llm.count(), 0);
}

#[tokio::test]
async fn tool_plan_tombstones_are_repaired_before_running() {
    let env = Env::new();
    // Agent tool + deny plan.
    let tools = env.agent_root.join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::write(tools.join("rm-all"), "#!/bin/sh\necho boom\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(tools.join("rm-all"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
    }
    std::fs::create_dir_all(env.agent_root.join("tool_plans")).unwrap();
    std::fs::write(
        env.agent_root.join("tool_plans").join("safe.toml"),
        "mode = \"deny\"\n[[deny]]\nname = \"rm-all\"\nreason = \"too dangerous\"\n",
    )
    .unwrap();
    let mut spec = work_spec("try the tool");
    spec.runtime.tool_plan = Some("safe".into());
    let sd = env.create_work(spec).await;
    let llm = ScriptedLlm::new(|req, _| match has_tool_result(req, "c1") {
        Some(r) => {
            assert!(r.contains("blocked by tool plan"), "{r}");
            text("blocked as expected")
        }
        None => tool_call("c1", "shell", json!({ "command": "rm-all" })),
    });
    // First drive prepares; then simulate a crash half-way through a later
    // preparation (tombstone gone, manifest stale).
    assert!(drive(&sd, &env.deps(llm.clone()), StopWhen::Finished)
        .await
        .is_finished());
    let bin = sd.runtime_bin_dir();
    let tombstone = bin.join(libopendan::runtime::bin_overlay::tombstone_name("rm-all"));
    assert!(tombstone.exists());
    std::fs::remove_file(tombstone).unwrap();
    let plan =
        libopendan::runtime::bin_plan_for(&sd.config().unwrap(), Some(&env.agent_root), None, &[])
            .unwrap();
    assert!(libopendan::runtime::bin_overlay::verify(&bin, &plan).is_err());
    libopendan::runtime::bin_overlay::prepare(&bin, &plan).unwrap();
    libopendan::runtime::bin_overlay::verify(&bin, &plan).unwrap();
}

#[tokio::test]
async fn stale_running_session_is_flagged_in_the_activity_view() {
    let env = Env::new();
    let sd = env.create_work(work_spec("x")).await;
    let agent = env.agent();
    let lease = match sd.acquire(holder("s")).unwrap() {
        Acquire::Acquired(l) => l,
        _ => panic!(),
    };
    let mut e = agent.sessions().lookup(sd.sid()).await.unwrap().unwrap();
    e.status.rev = 5;
    e.status.run_state = RunState::Running;
    e.status.updated_at_ms = 1;
    e.status.activity.heartbeat_ms = 1;
    agent
        .sessions()
        .report_state(&lease, sd.sid(), e.status.clone())
        .await
        .unwrap();
    let list = agent.activity().active(None, 10).await.unwrap();
    assert_eq!(list.len(), 1);
    assert!(list[0].possibly_interrupted);
    // Waiting sessions need no heartbeat.
    e.status.rev = 6;
    e.status.run_state = RunState::Waiting;
    agent
        .sessions()
        .report_state(&lease, sd.sid(), e.status.clone())
        .await
        .unwrap();
    assert!(!agent.activity().active(None, 10).await.unwrap()[0].possibly_interrupted);
    // Older revs are ignored.
    e.status.rev = 4;
    assert!(!agent
        .sessions()
        .report_state(&lease, sd.sid(), e.status)
        .await
        .unwrap());
}

#[test]
fn json_schemas_export() {
    let schemas = libopendan::protocol::json_schemas();
    assert!(schemas.len() >= 15);
    for (name, s) in schemas {
        assert!(s.is_object(), "{name}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn kevent_waker_wakes_before_the_poll_timeout() {
    use libopendan::channel::{KEventWaker, Waker};
    let client = Arc::new(buckyos_api::KEventClient::new_local("test-node"));
    let waker = Arc::new(KEventWaker::new(client.clone()));
    let ev = libopendan::ids::wake_event("jarvis.alice", "work-x");
    let w = waker.clone();
    let ev2 = ev.clone();
    let started = Instant::now();
    let h = tokio::spawn(async move { w.wait(Some(&ev2), Duration::from_secs(10)).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    waker.notify(&ev, json!({ "sid": "work-x" })).await;
    h.await.unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "woken by kevent, not by timeout"
    );
}

/// The parent dialogue a sub session gets is what was said, bounded by length
/// (prompt review TODO P1-7): no background lines, hand-overs, corrections or
/// routing replies; of a structured reply only its `reply`.
#[tokio::test]
async fn a_dialogue_excerpt_keeps_what_was_said() {
    use libopendan::api::{dialogue_excerpt, EXCERPT_MAX_CHARS};
    let env = Env::new();
    let sd = env.create_work(work_spec("x")).await;
    let lease = match sd.acquire(holder("w")).unwrap() {
        Acquire::Acquired(l) => l,
        _ => panic!(),
    };
    let user = |content: String| WorklogBody::UserMessage { run_id: "r".into(), turn: 1, content, brief: None };
    let said = |text: &str| WorklogBody::AssistantMessage {
        run_id: "r".into(),
        turn: 1,
        assistant: text.into(),
        tool_calls: Vec::new(),
    };
    let mut s = sd.load(&lease).unwrap();
    let old: Vec<WorklogBody> = (0..10).map(|i| user(format!("OLD{i} {}", "z".repeat(700)))).collect();
    s.append_worklog(&lease, old).unwrap();
    s.append_worklog(
        &lease,
        vec![
            user("<<background_context>>\n- owner: Alice <alice@example.com>\n<</background_context>>\nBuild me an HN reading site".into()),
            said(r#"{"reply":"I'll set it up.","topic":{"title":"HN"}}"#),
            user("Your reply does not meet the required format: missing field `reply`.".into()),
            said(r#"{"next_behavior":"analyze_intent"}"#),
            user("<context_switch to=\"chat_route\"/>\n<process_result behavior=\"analyze_intent\" status=\"ok\">{\"work\":1}</process_result>".into()),
            said("Started a work session for it."),
        ],
    )
    .unwrap();
    s.commit_state(&lease).unwrap();
    // Records are what was said: the host's own entries do not count.
    let ex = dialogue_excerpt(&sd, 3).unwrap();
    assert_eq!(
        ex,
        "[user] Build me an HN reading site\n[assistant] I'll set it up.\n[assistant] Started a work session for it.",
        "{ex}"
    );
    // Many long records: the latest that fit.
    let ex = dialogue_excerpt(&sd, 50).unwrap();
    assert!(ex.len() <= EXCERPT_MAX_CHARS + 700, "{}", ex.len());
    assert!(ex.ends_with("[assistant] Started a work session for it."));
    assert!(ex.contains("OLD9") && !ex.contains("OLD0"), "{ex}");
    assert!(!ex.contains("alice@example.com") && !ex.contains("required format") && !ex.contains("process_result"));
}
