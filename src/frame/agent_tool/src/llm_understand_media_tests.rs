use super::*;
use buckyos_api::{AiToolResultContent, AiUsage};

fn cli(args: &[&str]) -> Result<CliOpts, ParseError> {
    CliOpts::parse(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
}

#[test]
fn chunk_ids_are_object_ids() {
    let chunk = "mix256:8d11eaa912debbdd30ccbbebbdae7ac4950b321afaaf740dd98ad76af3d7cfdc19c9";
    assert!(looks_like_object_id(chunk));
    assert!(matches!(
        parse_media_locator(chunk),
        Ok(MediaSource::Resource(ResourceRef::NamedObject { .. }))
    ));
    assert!(!looks_like_object_id("notes/a.png"));
    assert!(!looks_like_object_id("a.png"));
}

#[test]
fn the_cli_takes_a_bare_locator_and_a_default_goal() {
    let o = cli(&["photo.png"]).ok().unwrap();
    assert_eq!(o.media, Value::String("photo.png".into()));
    assert_eq!(o.goal, DEFAULT_CLI_GOAL);
    let o = cli(&["cyfile:abc", "--goal", "what error is shown?"]).ok().unwrap();
    assert_eq!(o.media, Value::String("cyfile:abc".into()));
    assert_eq!(o.goal, "what error is shown?");
    // `--media` takes JSON or a locator.
    let o = cli(&["--media", r#"{"kind":"local_file","path":"/a.png"}"#]).ok().unwrap();
    assert_eq!(o.media["path"], "/a.png");
    let o = cli(&["--media", "https://example.com/a.png"]).ok().unwrap();
    assert_eq!(o.media, Value::String("https://example.com/a.png".into()));
    assert!(matches!(cli(&[]), Err(ParseError::Bad(_))));
    assert!(matches!(cli(&["a.png", "b.png"]), Err(ParseError::Bad(_))));
    assert!(matches!(cli(&["a.png", "--nope"]), Err(ParseError::Bad(_))));
    assert!(matches!(cli(&["--help"]), Err(ParseError::Help)));
}

#[test]
fn a_zone_file_parses_bare_or_in_any_media_field() {
    let book = "cyfs://home/English for Everyone (Audio).pdf";
    let expected = vec!["home".to_string(), "English for Everyone (Audio).pdf".to_string()];
    for value in [
        json!(book),
        json!({ "url": book }),
        json!({ "uri": book }),
        json!({ "kind": "local_file", "path": book }),
        json!({ "kind": "named_object", "obj_id": book }),
    ] {
        match parse_media_arg(&value).unwrap().source {
            MediaSource::ZoneFile { zone: None, segments } => assert_eq!(segments, expected, "{value}"),
            other => panic!("{value}: {other:?}"),
        }
    }
    let id = ObjId::new(OBJECT).unwrap();
    let in_url = json!({ "kind": "named_object", "obj_id": format!("cyfs://{}/", id.to_base32()) });
    assert!(matches!(
        parse_media_arg(&in_url).unwrap().source,
        MediaSource::Resource(ResourceRef::NamedObject { obj_id }) if obj_id == id
    ));
    // A path that is not a file in the process's directory is still a path:
    // resolution tries the session workspace and the Zone.
    assert!(matches!(
        parse_media_arg(&json!("/home/alice/Documents/report.pdf")).unwrap().source,
        MediaSource::LocalFile(_)
    ));
    assert!(matches!(
        parse_media_arg(&json!("frame008.png")).unwrap().source,
        MediaSource::LocalFile(_)
    ));
    assert!(parse_media_arg(&json!("not-a-locator")).is_err());
}

#[test]
fn purify_history_omits_media_payloads() {
    let history = vec![AiMessage::new(
        AiRole::User,
        vec![
            AiContent::text("see this"),
            AiContent::image(ResourceRef::Base64 {
                mime: "image/png".to_string(),
                data_base64: "AAAA".repeat(20),
            }),
        ],
    )];

    let out = purify_history(&history);
    let text = serde_json::to_string(&out).unwrap();
    assert!(text.contains("media omitted"));
    assert!(!text.contains("AAAA"));
    assert!(!matches!(out[0].content[1], AiContent::Image { .. }));
}

#[test]
fn purify_tool_result_media_to_text() {
    let history = vec![AiMessage::new(
        AiRole::Tool,
        vec![AiContent::ToolResult {
            call_id: "c1".to_string(),
            content: vec![AiToolResultContent::Image {
                source: ResourceRef::Url {
                    url: "https://example.test/a.png".to_string(),
                    mime_hint: Some("image/png".to_string()),
                },
            }],
            is_error: false,
        }],
    )];

    let out = purify_history(&history);
    let AiContent::ToolResult { content, .. } = &out[0].content[0] else {
        panic!("expected tool result");
    };
    assert!(matches!(content[0], AiToolResultContent::Text { .. }));
}

#[test]
fn render_report_is_compact_text() {
    let report = UnderstandingReport {
        observations: vec![ObservationItem {
            id: "obs-1".to_string(),
            description: "A red error banner is visible.".to_string(),
            location: Some("page 3".to_string()),
        }],
        reasoning: "obs-1 indicates an error state.".to_string(),
        conclusion: "The screen shows an error.".to_string(),
        confidence: Confidence::Observed,
    };
    let text = render_report(&report);
    assert!(text.contains("Observations:"));
    assert!(text.contains("- obs-1 (page 3): A red error banner"));
    assert!(text.contains("Confidence: Observed"));
}

#[test]
fn masked_resource_id_preserves_type_and_masks_payload() {
    let source: ResourceRef = serde_json::from_value(json!({
        "kind": "named_object",
        "obj_id": "cyfile:d05ec9f1d9ff3713fda374c2ad1e1a9ff1b168c941772df29769935fbbb49fdd"
    }))
    .unwrap();
    assert_eq!(masked_resource_id(&source), "cyfile:d05ec9f1…bbb49fdd");
}

#[test]
fn build_request_disables_web_search_for_media_side_context() {
    let opts = RunOpts {
        media_value: json!({}),
        session_id: None,
        goal: "describe image".to_string(),
        parent_history: Vec::new(),
        work_dir: None,
        model: None,
        summary_model: DEFAULT_SUMMARY_MODEL_ALIAS.to_string(),
        target_tokens: DEFAULT_TARGET_TOKENS,
        max_completion_tokens: DEFAULT_MAX_COMPLETION_TOKENS,
        pages: BTreeSet::new(),
        time: None,
        detail: None,
    };

    let input = build_input(
        &opts,
        vec![AiContent::image(ResourceRef::Base64 {
            mime: "image/png".to_string(),
            data_base64: "AAAA".to_string(),
        })],
        Vec::new(),
    );
    assert_eq!(input.len(), 2);
    assert_eq!(input[0].role, AiRole::System);
    let overrides = media_overrides(
        &opts,
        VISION_MODEL_ALIAS.to_string(),
        PathBuf::from("/tmp/x"),
    );
    assert!(matches!(&input[0].content[0], AiContent::Text { text } if text.contains("[unclear]") && text.ends_with("Do not call tools.")));
    assert_eq!(overrides.max_tokens, Some(16_384));
    assert_eq!(overrides.tools, Some(false));
    assert!(overrides.json);
    assert!(overrides
        .disable_capabilities
        .contains(&"web_search".to_string()));
}

#[test]
fn caller_can_raise_media_output_budget() {
    let opts = RunOpts::from_tool_args(json!({
        "media": { "kind": "url", "url": "https://example.test/video.mp4" },
        "goal": "produce a detailed timeline",
        "max_completion_tokens": 16384
    }))
    .expect("caller-selected media budget should be accepted");
    let overrides = media_overrides(
        &opts,
        MEDIA_MODEL_ALIAS.to_string(),
        PathBuf::from("/tmp/x"),
    );
    assert_eq!(overrides.max_tokens, Some(16_384));
    let with_time = RunOpts::from_tool_args(json!({
        "media": "/tmp/clip.mp4", "goal": "what is said", "time": "01:00-02:30"
    }))
    .unwrap();
    assert_eq!(with_time.time, Some((60_000, 150_000)));
    assert!(RunOpts::from_tool_args(json!({"media": "/tmp/a.mp4", "goal": "x", "time": "soon"})).is_err());
}

#[test]
fn omitted_media_output_budget_uses_default() {
    let opts = RunOpts::from_tool_args(json!({
        "media": { "kind": "url", "url": "https://example.test/image.png" },
        "goal": "describe the image"
    }))
    .expect("omitted media budget should use the default");
    assert_eq!(opts.max_completion_tokens, DEFAULT_MAX_COMPLETION_TOKENS);
}

#[test]
fn media_tool_schema_requires_caller_budget() {
    let spec = LlmUnderstandMediaTool::new().spec();
    let required = spec.args_schema["required"]
        .as_array()
        .expect("required array");
    assert!(required.contains(&json!("media")));
    assert!(required.contains(&json!("goal")));
    assert!(required.contains(&json!("max_completion_tokens")));
    assert_eq!(spec.args_schema["additionalProperties"], json!(false));
}

#[test]
fn media_output_budget_leaves_room_for_thinking() {
    assert_eq!(normalize_completion_tokens(1), 16_384);
    assert_eq!(normalize_completion_tokens(2_048), 16_384);
    assert_eq!(normalize_completion_tokens(16_384), 16_384);
    assert_eq!(normalize_completion_tokens(32_768), 32_768);
}

#[test]
fn images_read_with_vision_and_the_rest_with_media() {
    assert_eq!(sniff_video_mime(b"\0\0\0\x18ftypisom"), Some("video/mp4"));
    assert_eq!(
        sniff_video_mime(&[0x1a, 0x45, 0xdf, 0xa3, 0x01]),
        Some("video/webm")
    );
    assert_eq!(sniff_document_mime(b"%PDF-1.7"), Some("application/pdf"));
    assert_eq!(
        sniff_archive_mime(b"PK\x03\x04archive"),
        Some("application/zip")
    );
    assert_eq!(default_model_alias("audio/mpeg"), "llm.media");
    assert_eq!(default_model_alias("video/mp4"), "llm.media");
    assert_eq!(default_model_alias("application/pdf"), "llm.media");
    assert_eq!(default_model_alias("image/png"), "llm.vision");
}

const OBJECT: &str = "cyfile:d05ec9f1d9ff3713fda374c2ad1e1a9ff1b168c941772df29769935fbbb49fdd";

fn resolved(mime: &str, size: u64, head: &[u8], name: Option<&str>) -> ResolvedMedia {
    ResolvedMedia {
        payload: MediaPayload::Object(ObjId::new(OBJECT).unwrap()),
        mime: mime.to_string(),
        size,
        name: name.map(str::to_string),
        head: head.to_vec(),
        _download: None,
    }
}

#[tokio::test]
async fn the_model_reads_objects_itself_and_gets_small_local_media_inline() {
    let object = resolved("image/png", 10, b"", Some("a.png"));
    assert!(matches!(
        object.model_source().await.unwrap(),
        ResourceRef::NamedObject { .. }
    ));
    let inline = ResolvedMedia {
        payload: MediaPayload::Bytes(b"abc".to_vec()),
        mime: "image/png".to_string(),
        size: 3,
        name: None,
        head: Vec::new(),
        _download: None,
    };
    assert!(inline.object_id().is_none());
    assert_eq!(inline.label(), "<inline media>");
    let ResourceRef::Base64 { mime, data_base64 } = inline.model_source().await.unwrap() else {
        panic!("small local media stays inline");
    };
    assert_eq!((mime.as_str(), data_base64.as_str()), ("image/png", "YWJj"));
}

#[test]
fn named_media_trusts_content_unless_a_name_says_more_than_zip() {
    let zip = b"PK\x03\x04";
    assert_eq!(
        named_media_mime(zip, Some("a.pptx"), None, None).as_deref(),
        Some("application/vnd.openxmlformats-officedocument.presentationml.presentation")
    );
    assert_eq!(named_media_mime(zip, None, None, None).as_deref(), Some("application/zip"));
    let m4a = b"\x00\x00\x00\x1cftypM4A \x00\x00\x02\x00";
    assert_eq!(named_media_mime(m4a, Some("memo.m4a"), None, None).as_deref(), Some("audio/mp4"));
    assert_eq!(named_media_mime(m4a, Some("clip.mp4"), None, None).as_deref(), Some("video/mp4"));
    let webm = b"\x1a\x45\xdf\xa3\x9fB\x86\x81\x01";
    assert_eq!(
        named_media_mime(webm, Some("voice.webm"), Some("audio/webm".to_string()), None).as_deref(),
        Some("audio/webm")
    );
    assert_eq!(
        named_media_mime(b"%PDF-1.7", Some("a.bin"), Some("text/plain".to_string()), None).as_deref(),
        Some("application/pdf")
    );
    assert_eq!(
        named_media_mime(b"??", None, Some("application/octet-stream".to_string()), Some("audio/mpeg".to_string())).as_deref(),
        Some("audio/mpeg")
    );
}

#[tokio::test]
async fn a_local_file_is_only_probed_and_bounded() {
    let dir = std::env::temp_dir().join(format!("llm_understand_media-probe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.png");
    std::fs::write(&path, vec![7u8; PROBE_HEAD_BYTES + 10]).unwrap();
    let (size, head) = probe_file(&path).await.unwrap();
    assert_eq!(size as usize, PROBE_HEAD_BYTES + 10);
    assert_eq!(head.len(), PROBE_HEAD_BYTES);
    let empty = dir.join("empty.png");
    std::fs::write(&empty, b"").unwrap();
    assert!(probe_file(&empty).await.unwrap_err().contains("empty"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_kernel_judges_by_the_model_and_by_cheap_facts() {
    use buckyos_api::features;
    use buckyos_api::media_fit::{direct_verdict, ModelMediaProfile};
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
    png.extend_from_slice(&4096u32.to_be_bytes());
    png.extend_from_slice(&1024u32.to_be_bytes());
    let image = resolved("image/png", 1000, &png, Some("a.png"));
    let facts = flow::facts_of(&image);
    assert_eq!((facts.width, facts.height), (Some(4096), Some(1024)));
    let vision = |edge: u64| ModelMediaProfile {
        exact_model: "m@p".into(),
        capabilities: [features::VISION.to_string()].into_iter().collect(),
        limits: [("image.max_input_bytes".to_string(), 5_000_000), ("image.max_long_edge".to_string(), edge)].into_iter().collect(),
        mime_types: Default::default(),
    };
    assert!(direct_verdict(&facts, &vision(2048)).is_err(), "too large: the workflow makes it smaller");
    assert!(direct_verdict(&facts, &vision(8192)).is_ok());
    let listens = ModelMediaProfile {
        exact_model: "m@p".into(),
        capabilities: [features::AUDIO_UNDERSTAND.to_string()].into_iter().collect(),
        limits: [("audio.max_input_bytes".to_string(), 20_000_000)].into_iter().collect(),
        mime_types: Default::default(),
    };
    let voice = flow::facts_of(&resolved("audio/webm", 40_000, b"\x1a\x45\xdf\xa3", Some("voice.webm")));
    assert!(direct_verdict(&voice, &listens).is_ok());
    assert!(direct_verdict(&voice, &ModelMediaProfile::default()).is_err(), "a model that does not listen gets a transcript");
    let pdf = flow::facts_of(&resolved("application/pdf", 1000, b"%PDF-1.7", Some("a.pdf")));
    assert!(direct_verdict(&pdf, &listens).is_err());
    let zip = flow::facts_of(&resolved("application/zip", 1000, b"PK\x03\x04", Some("a.zip")));
    assert!(direct_verdict(&zip, &listens).is_err());
}

#[test]
fn results_carry_the_decision_the_trace_and_notes() {
    let opts = RunOpts::from_tool_args(json!({
        "media": { "kind": "named_object", "obj_id": OBJECT },
        "goal": "describe",
        "max_completion_tokens": 100
    }))
    .unwrap();
    let decision = flow::Decision {
        kind: "file",
        not_direct: Some("audio: the model has no `audio_understand`".into()),
        reason: "transcribed".into(),
        model: "m@p via llm.media".into(),
        workflow: Some("media.understand".into()),
        obj_id: Some(OBJECT.into()),
        mime: "audio/webm".into(),
    };
    let trace = PipelineTrace {
        workflow_id: "media.understand".to_string(),
        run_id: "run-9".to_string(),
        revision: "rev".to_string(),
        status: "completed".to_string(),
        ..Default::default()
    };
    let mut result = build_error_result(&opts, "boom");
    result.output = Some("Conclusion:\nok".to_string());
    attach_details(&mut result, &decision, Some(&trace), Some(&json!({"sent": {"width": 2048}})), Some(Path::new("/c/cyfile-ab")));
    append_notes(&mut result, &["Note: the model did not hear the recording.".to_string()]);
    assert_eq!(result.details["media_decision"]["kind"], "file");
    assert_eq!(result.details["media_decision"]["workflow"], "media.understand");
    assert_eq!(result.details["pipeline_trace"]["revision"], "rev");
    assert_eq!(result.details["media_preprocess"]["sent"]["width"], 2048);
    assert_eq!(result.details["folder"]["dir"], "/c/cyfile-ab");
    assert!(result.output.unwrap().ends_with("did not hear the recording."));
    let mut failed = build_error_result(&opts, "refused");
    append_notes(&mut failed, &["see the folder".to_string()]);
    assert!(failed.summary.ends_with("see the folder"));
}

#[test]
fn build_request_preserves_timestamped_video_frames() {
    let opts = RunOpts {
        media_value: json!({}),
        session_id: None,
        goal: "find the action time".to_string(),
        parent_history: Vec::new(),
        work_dir: None,
        model: None,
        summary_model: DEFAULT_SUMMARY_MODEL_ALIAS.to_string(),
        target_tokens: DEFAULT_TARGET_TOKENS,
        max_completion_tokens: DEFAULT_MAX_COMPLETION_TOKENS,
        pages: BTreeSet::new(),
        time: None,
        detail: None,
    };
    let media_content = vec![
        AiContent::text("Frame at 1.250 seconds:"),
        AiContent::image(ResourceRef::Base64 {
            mime: "image/jpeg".to_string(),
            data_base64: "AAAA".to_string(),
        }),
    ];
    let input = build_input(&opts, media_content, Vec::new());
    let user = input.last().expect("user message");
    assert!(matches!(
        &user.content[0],
        AiContent::Text { text } if text.contains("1.250 seconds")
    ));
    assert!(matches!(&user.content[1], AiContent::Image { .. }));
}

#[test]
fn parse_error_result_persists_raw_output_diagnostics() {
    let work_dir = std::env::temp_dir().join(format!(
        "llm_understand_media-test-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let run_id = "20260524-234831-test";
    let raw = "{\n  \"observations\": [";
    let mut record = crate::xllm::RunRecord::synthetic(
        run_id,
        &work_dir,
        crate::xllm::RunStatus::Completed,
    );
    record.result = Some(crate::xllm::RunResultRecord {
        raw: raw.to_string(),
        extracted: None,
        extract_error: None,
        json_valid: None,
        json_error: None,
        response_model: None,
    });
    record.usage.main = Some(AiUsage {
        input_tokens: Some(1),
        output_tokens: Some(2),
        total_tokens: Some(3),
        ..Default::default()
    });
    let outcome = RunOutcome::Completed(record);

    let (result, exit_code) = build_outcome_result(
        outcome,
        "image/png",
        &work_dir,
        run_id,
        "describe image",
        "cyfile:12345678…90abcdef",
        false,
    );

    assert_eq!(exit_code, CLI_EXIT_ERROR);
    assert_eq!(result.status, AgentToolStatus::Error);
    assert_eq!(result.details["output_kind"], "text");
    assert_eq!(result.details["raw_output"], raw);
    let raw_output_path = result.details["raw_output_path"].as_str().unwrap();
    assert_eq!(std::fs::read_to_string(raw_output_path).unwrap(), raw);
    assert!(result.details["final_outcome_path"]
        .as_str()
        .unwrap()
        .ends_with("run.json"));

    let _ = std::fs::remove_dir_all(work_dir);
}

#[test]
fn a_report_wrapped_in_an_array_still_answers() {
    let work_dir = tempfile::tempdir().unwrap();
    let mut record = crate::xllm::RunRecord::synthetic("r1", work_dir.path(), crate::xllm::RunStatus::Completed);
    record.result = Some(crate::xllm::RunResultRecord {
        raw: r#"[{"observations":[{"id":"obs-1","description":"A man asks a question in Mandarin.","where":"00:00–00:03"}],"reasoning":"obs-1","conclusion":"今天晚上要出去吗？","confidence":"Uncertain"}]"#.to_string(),
        extracted: None,
        extract_error: None,
        json_valid: None,
        json_error: None,
        response_model: None,
    });
    let (result, code) = build_outcome_result(RunOutcome::Completed(record), "audio/webm", work_dir.path(), "r1", "what is said?", "cyfile:a", false);
    assert_eq!((result.status, code), (AgentToolStatus::Success, CLI_EXIT_SUCCESS));
    assert!(result.output.unwrap().contains("今天晚上要出去吗"));
}

#[test]
fn a_folder_reading_that_ends_in_prose_still_answers() {
    let work_dir = tempfile::tempdir().unwrap();
    let mut record = crate::xllm::RunRecord::synthetic("r1", work_dir.path(), crate::xllm::RunStatus::Completed);
    record.result = Some(crate::xllm::RunResultRecord {
        raw: "Page 212 says the treaty was signed in 1648.".to_string(),
        extracted: None,
        extract_error: None,
        json_valid: None,
        json_error: None,
        response_model: None,
    });
    let (result, code) = build_outcome_result(RunOutcome::Completed(record.clone()), "application/pdf", work_dir.path(), "r1", "when?", "cyfile:a", true);
    assert_eq!(code, CLI_EXIT_SUCCESS);
    assert_eq!(result.details["confidence"], "Uncertain");
    assert!(result.output.unwrap().contains("signed in 1648"));
    let (strict, code) = build_outcome_result(RunOutcome::Completed(record), "application/pdf", work_dir.path(), "r1", "when?", "cyfile:a", false);
    assert_eq!((strict.status, code), (AgentToolStatus::Error, CLI_EXIT_ERROR));
}

#[test]
fn the_cli_takes_pages_and_a_stretch() {
    let o = cli(&["/c/cyfile-ab", "--pages", "3-4", "--goal", "x"]).ok().unwrap();
    assert_eq!(o.pages.into_iter().collect::<Vec<_>>(), vec![3, 4]);
    let o = cli(&["talk.mp4", "--time", "1:00-2:00"]).ok().unwrap();
    assert_eq!(o.time, Some((60_000, 120_000)));
    assert!(matches!(cli(&["talk.mp4", "--time", "2:00"]), Err(ParseError::Bad(_))));
    assert!(o.detail.is_none());
    let o = cli(&["talk.mp4", "--time", "00:08.1-00:08.9", "--detail", "close"]).ok().unwrap();
    assert_eq!((o.time, o.detail), (Some((8_100, 8_900)), Some(stills::Detail::Close)));
    assert!(matches!(cli(&["talk.mp4", "--detail", "deep"]), Err(ParseError::Bad(_))));
    let tool = |detail: Value| RunOpts::from_tool_args(json!({"media": "talk.mp4", "goal": "g", "max_completion_tokens": 100, "detail": detail}));
    assert_eq!(tool(json!("survey")).unwrap().detail, Some(stills::Detail::Survey));
    assert!(tool(json!("all")).is_err() && tool(Value::Null).unwrap().detail.is_none());
}

#[test]
fn parse_media_arg_keeps_typed_object_ids() {
    let arg = parse_media_arg(&json!({
        "kind": "named_object",
        "obj_id": "cyfile:f155c4725272667e44761ec037d8247aae48848c5a33d86e88303d5841228b9f",
        "mime_hint": "video/mp4",
    }))
    .expect("typed object id must stay a named_object");
    assert_eq!(arg.mime_hint.as_deref(), Some("video/mp4"));
    assert!(matches!(
        arg.source,
        MediaSource::Resource(ResourceRef::NamedObject { .. })
    ));
}

#[test]
fn parse_media_arg_accepts_url_and_data_url() {
    let url = parse_media_arg(&json!({ "url": "https://example.test/a.mp4" })).unwrap();
    assert!(matches!(
        url.source,
        MediaSource::Resource(ResourceRef::Url { .. })
    ));

    let data = parse_media_arg(&json!("data:image/png;base64,AAAA")).unwrap();
    match data.source {
        MediaSource::Resource(ResourceRef::Base64 { mime, data_base64 }) => {
            assert_eq!(mime, "image/png");
            assert_eq!(data_base64, "AAAA");
        }
        other => panic!("expected base64 media, got {other:?}"),
    }
}

#[test]
fn parse_media_arg_accepts_local_files_including_paths_mistaken_for_ids() {
    let dir = std::env::temp_dir().join(format!("lum-media-arg-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("frame008.png");
    std::fs::write(&file, b"png-bytes").unwrap();
    let file_str = file.to_string_lossy().to_string();

    let explicit =
        parse_media_arg(&json!({ "kind": "local_file", "path": file_str.clone() })).unwrap();
    assert!(matches!(explicit.source, MediaSource::LocalFile(_)));

    let bare = parse_media_arg(&json!(file_str.clone())).unwrap();
    assert!(matches!(bare.source, MediaSource::LocalFile(_)));

    // The mistake that motivated this: a filesystem path passed as an
    // object id must become a local file, not a base32 decode failure.
    let coerced =
        parse_media_arg(&json!({ "kind": "named_object", "obj_id": file_str })).unwrap();
    match coerced.source {
        MediaSource::LocalFile(path) => {
            assert_eq!(path.file_name().unwrap(), "frame008.png")
        }
        other => panic!("expected a local file, got {other:?}"),
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_local_file_reports_every_candidate_path() {
    let missing = "definitely-missing-frame-9f3a.png";
    let err = resolve_local_file_path(Path::new(missing), Some("ui-test")).unwrap_err();
    assert!(err.contains("does not exist"), "{err}");
    assert!(err.contains("absolute path"), "{err}");
}

#[test]
fn media_finds_sessions_directly_in_the_agents_data_directory() {
    if let Some(root) = env_path("BUCKYOS_MEDIA_ROOT_TEST") {
        let candidates = local_path_candidates(Path::new("frame.png"), Some("ui-test"));
        assert!(candidates.contains(&root.join("sessions/ui-test/frame.png")));
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "llm_understand_media::tests::media_finds_sessions_directly_in_the_agents_data_directory"])
        .env_remove(crate::runtime_context::OPENDAN_AGENT_ROOT_ENV)
        .env("BUCKYOS_DATA_DIR", root.path())
        .env("BUCKYOS_MEDIA_ROOT_TEST", root.path())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    assert!(String::from_utf8_lossy(&out.stdout).contains("1 passed"));
}

#[test]
fn relative_paths_also_consider_the_session_workspace() {
    let agent_root = PathBuf::from("/opt/agent");
    let candidates =
        local_path_candidates_under(Path::new("frame008.png"), Some("ui-abc"), &[agent_root]);
    assert_eq!(candidates[0], PathBuf::from("frame008.png"));
    assert_eq!(
        candidates[1],
        PathBuf::from("/opt/agent/sessions/ui-abc/frame008.png")
    );

    // Absolute paths are taken verbatim, and an unknown session adds
    // nothing.
    assert_eq!(
        local_path_candidates_under(Path::new("/tmp/x.png"), Some("ui-abc"), &[]),
        vec![PathBuf::from("/tmp/x.png")]
    );
    assert_eq!(
        local_path_candidates_under(Path::new("a.png"), None, &[PathBuf::from("/opt/agent")]),
        vec![PathBuf::from("a.png")]
    );
}
