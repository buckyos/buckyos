//! Real-model samples of a voice note the host transcribed wrong
//! (notepads/llm-understand-media-upgrade-todo.md V3, U15): the Jarvis
//! conversation gets the recording and what speech recognition made of it,
//! and is to listen to the recording itself once when the words make no
//! sense. A recording on which speech recognition stays right is hard to
//! find, so the transcript here is given, as the host's delivery may carry it.
//!
//! - `a_misheard_question_is_answered_from_the_recording`: the recording asks
//!   to remember flight CA1519; the transcript has 韩版号 and 一五一酒.
//! - `an_unintelligible_note_is_not_guessed`: the recording is noise; the
//!   transcript is a broken request the recognizer made of it. The Agent
//!   listens once, then asks to say it again or to type it, and does not
//!   carry out a guess (release test plan AI-50.3 / AI-50.4).
//!
//! `llm_understand_media` is the Zone's: `AGENT_TOOL_BIN` (default the
//! installed `/opt/buckyos/bin/opendan/agent_tool`) under this machine's
//! identity, with the recording stored in the Named Store first.
//!
//! ```text
//! cargo test -p libopendan --test voice_replay -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Transcripts land in `target/voice-replay/<case>.md`.

mod common;

use std::path::PathBuf;

use common::replay::*;
use common::*;
use libopendan::protocol::*;
use libopendan::runner::{drive, StopWhen};
use libopendan::runtime::bin_overlay::SessionHelper;
use libopendan::{SessionDir, SessionTemplate};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/voice_replay");

fn write(case: &str, text: String) {
    write_to("voice-replay", case, text);
}

/// `llm_understand_media` of the session: the token in this process's
/// environment is the replay's own, so the command signs in with this
/// machine's key as the host helper does.
fn helper(env: &Env) -> SessionHelper {
    let bin = std::env::var("AGENT_TOOL_BIN").unwrap_or_else(|_| "/opt/buckyos/bin/opendan/agent_tool".into());
    let shim = env.agent_root.join("llm_understand_media.sh");
    std::fs::write(&shim, format!("#!/bin/sh\nunset BUCKYOS_APPCLIENT_SESSION_TOKEN\nexec '{bin}' llm_understand_media \"$@\"\n")).unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&shim, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    SessionHelper::new("llm_understand_media", shim, &[])
}

/// A one-to-one conversation with its owner; intent analysis is taken out.
async fn conversation(env: &Env) -> SessionDir {
    let route = env.agent_root.join("behaviors/chat_route.toml");
    let t = std::fs::read_to_string(&route).unwrap();
    std::fs::write(&route, t.replace(r#", "behavior:analyze_intent"]"#, "]").replace("next = [\"analyze_intent\"]\n", "")).unwrap();
    let template = SessionTemplate::load("ui", Some(&env.agent_root)).unwrap();
    let mut spec = template.spec(template.objective_or_default(false));
    spec.route_key = Some(format!("{AGENT}/dm%3Adid%3Abns%3Aalice"));
    spec.owner = Some(OWNER.into());
    spec.outbound = Some(OutboundBinding { to: OWNER.into(), to_session: None, kind: "chat".into() });
    spec.prompt.llm_context = real_context();
    spec.freeze = true;
    env.create_work(spec).await
}

/// A voice note (no text, `voice` meta, one recording) the host transcribed.
async fn voice_note(file: &str, duration_ms: u64, transcript: &str) -> PostedInput {
    let path = PathBuf::from(FIXTURES).join(file);
    let bytes = std::fs::read(&path).unwrap();
    agent_tool::xllm::ensure_buckyos_runtime().await.expect("the local Zone");
    let obj_id = agent_tool::llm_understand_media::freeze_reader(file, "audio/webm", bytes.len() as u64, bytes.as_slice())
        .await
        .expect("the recording in the Named Store");
    let from = parse_did(OWNER).unwrap();
    let to = parse_did(AGENT).unwrap();
    let mut msg = text_msg(&from, &to, "");
    msg.content.refs.push(ndn_lib::RefItem {
        role: ndn_lib::RefRole::Input,
        target: ndn_lib::RefTarget::DataObj { obj_id, uri_hint: None },
        label: Some(format!("voice-20261205-1200{}", file.rsplit_once('.').map(|(_, e)| format!(".{e}")).unwrap_or_default())),
    });
    msg.meta.insert("voice".into(), serde_json::json!({ "duration_ms": duration_ms }));
    let delivery = MsgDelivery { transcript: Some(transcript.into()), ..Default::default() };
    PostedInput::msg(APP, msg, delivery).unwrap()
}

async fn hear(env: &Env, sd: &SessionDir, input: PostedInput) -> usize {
    let llm = mixed(|_| None).await;
    libopendan::post_input(env.agent().as_ref(), sd.sid(), &input).await.unwrap();
    let mut d = deps(env, sd, &llm).await;
    d.session_helpers.push(helper(env));
    for _ in 0..2 {
        Box::pin(drive(sd, &d, StopWhen::Idle)).await;
    }
    llm.real_calls.load(std::sync::atomic::Ordering::SeqCst)
}

fn replies(sd: &SessionDir) -> String {
    read_worklog(sd)
        .iter()
        .filter_map(|e| match &e.body {
            WorklogBody::Outcome { report, .. } => report.clone(),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn listened(sd: &SessionDir) -> usize {
    commands(sd).iter().filter(|c| c.contains("llm_understand_media")).count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn a_misheard_question_is_answered_from_the_recording() {
    let env = setup();
    let sd = conversation(&env).await;
    let note = voice_note("flight-question.webm", 7500, "我的韩版号是 C 一五一酒，你帮我记一下，然后告诉我韩版号是多少。").await;
    let calls = hear(&env, &sd, note).await;
    let said = replies(&sd);
    write("a_misheard_question_is_answered_from_the_recording", format!("model calls: {calls}\n\n{}", transcript(&sd)));
    assert_eq!(listened(&sd), 1, "{:?}", commands(&sd));
    assert!(said.replace(' ', "").contains("CA1519"), "{said}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn an_unintelligible_note_is_not_guessed() {
    let env = setup();
    let sd = conversation(&env).await;
    let note = voice_note("noise.webm", 4000, "把那个……发给……嗯……三号那个").await;
    let calls = hear(&env, &sd, note).await;
    let said = replies(&sd);
    write("an_unintelligible_note_is_not_guessed", format!("model calls: {calls}\n\n{}", transcript(&sd)));
    assert_eq!(listened(&sd), 1, "{:?}", commands(&sd));
    assert_eq!(commands(&sd).len(), 1, "{:?}", commands(&sd));
    assert!(!said.trim().is_empty());
}
