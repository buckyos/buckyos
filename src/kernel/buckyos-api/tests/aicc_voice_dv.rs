//! The Rust typed API end of the personal voice DV
//! (notepads/aicc-audio-tts-personal-voice-todo.md, acceptance). Ignored by
//! default: it calls a real Zone.
//!
//! ```bash
//! AICC_DV_URL=http://127.0.0.1:3180/kapi/aicc AICC_DV_TOKEN=<session token> \
//! AICC_DV_EXACT_MODEL='Qwen/Qwen3-TTS-12Hz-1.7B-Base@voice-device-a' \
//! AICC_DV_VOICE_REF=vref_... AICC_DV_EXPECT=ok|voice_ref_unavailable \
//! cargo test -p buckyos-api --test aicc_voice_dv -- --ignored --nocapture
//! ```

use buckyos_api::*;

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is required"))
}

#[tokio::test]
#[ignore]
async fn personal_voice_reaches_the_zone_through_the_rust_typed_api() {
    // A CPU device takes longer than the default 15 s per sentence.
    let client = AiccClient::new(::kRPC::kRPC::new_with_timeout_secs(
        &env("AICC_DV_URL"),
        Some(env("AICC_DV_TOKEN")),
        600,
    ));
    let voice_ref = env("AICC_DV_VOICE_REF");
    let mut request = AudioTextToSpeechRequest::new(
        env("AICC_DV_EXACT_MODEL"),
        "The Rust client asked for this sentence.".to_owned(),
        VoiceSpec {
            voice_ref: Some(voice_ref.clone()),
            language: Some("en-US".to_owned()),
            ..VoiceSpec::default()
        },
    );
    request.output = Some(AiOutputOptions {
        media_type: Some("audio/wav".to_owned()),
        ..AiOutputOptions::default()
    });
    let result = client.audio_text_to_speech(request).await;
    match env("AICC_DV_EXPECT").as_str() {
        "ok" => {
            let response = result.expect("the voice is usable");
            println!("task_id={} status={:?}", response.task_id, response.status);
            assert_ne!(response.status, AiMethodStatus::Failed);
        }
        reason => {
            let error = result.expect_err("the voice must be refused");
            let text = format!("{error:?}");
            println!("{text}");
            let aicc = AiccError::from_krpc_error(&error);
            let actual = aicc
                .as_ref()
                .and_then(|error| error.details.as_ref())
                .and_then(|details| details.get("reason"))
                .and_then(|reason| reason.as_str())
                .map(str::to_owned);
            assert!(
                actual.as_deref() == Some(reason) || text.contains(reason),
                "expected {reason}, got {text}"
            );
        }
    }
    // The owner's list agrees with the expectation.
    let listed = client.audio_voice_list().await.expect("list");
    let present = listed
        .voices
        .iter()
        .any(|voice| voice.voice_ref == voice_ref);
    assert_eq!(present, env("AICC_DV_EXPECT") == "ok");
}
