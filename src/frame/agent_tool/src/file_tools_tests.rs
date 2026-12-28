use super::*;
use tempfile::tempdir;

fn test_session() -> SessionRuntimeContext {
    SessionRuntimeContext {
        trace_id: "trace".to_string(),
        agent_name: "agent".to_string(),
        behavior: "test".to_string(),
        tool_call_index: 0,
        wakeup_id: "wake".to_string(),
        session_id: "session".to_string(),
        read_token_limit: crate::DEFAULT_READ_TOKEN_LIMIT,
    }
}

fn pr(value: Json, total: usize) -> Result<Option<(usize, usize)>, AgentToolError> {
    parse_line_range(Some(&value), total)
}

#[test]
fn parse_line_range_text_formats() {
    assert_eq!(pr(json!("10,20"), 100).expect("parse"), Some((10, 20)));
    assert_eq!(pr(json!("10:20"), 100).expect("parse"), Some((10, 20)));
    assert_eq!(pr(json!("10"), 100).expect("parse"), Some((10, 10)));
    assert_eq!(pr(json!("10,+5"), 100).expect("parse"), Some((10, 14)));
    assert_eq!(pr(json!(",30"), 100).expect("parse"), Some((1, 30)));
    assert_eq!(pr(json!("-30,"), 100).expect("parse"), Some((71, 100)));
    assert_eq!(pr(json!("-30,$"), 100).expect("parse"), Some((71, 100)));
    assert_eq!(pr(json!("-1"), 100).expect("parse"), Some((100, 100)));
    assert_eq!(pr(json!("-5,-1"), 100).expect("parse"), Some((96, 100)));
    assert_eq!(pr(json!("10,$"), 100).expect("parse"), Some((10, 100)));
    assert_eq!(pr(json!("$"), 100).expect("parse"), Some((100, 100)));
    assert_eq!(pr(json!("1-2"), 100).expect("parse"), Some((1, 2)));
    assert_eq!(pr(json!("-"), 100).expect("parse"), None);
}

#[test]
fn compact_cmd_param_preview_truncates_with_line_hint() {
    let mut raw = String::new();
    for i in 0..120 {
        raw.push_str(format!("line-{i:04}\n").as_str());
    }
    let preview = compact_cmd_param_preview(&raw);
    assert!(preview.contains("...(total 120 lines)..."));
    assert!(preview.contains("line-0000\\nline-0001\\n"));
    assert!(preview.contains("line-0118\\nline-0119\\n"));
}

#[test]
fn compact_cmd_param_preview_keeps_short_text() {
    let preview = compact_cmd_param_preview("hello\nworld");
    assert_eq!(preview, "hello\\nworld");
}

#[test]
fn build_read_result_cmd_line_uses_compact_preview_for_first_chunk() {
    let mut chunk = String::new();
    for _ in 0..80 {
        chunk.push_str("line-x\n");
    }
    let cmd = build_read_result_cmd_line("demo.txt", Some(&chunk), Some(&json!("1-5")));
    assert!(cmd.contains("read_file demo.txt first_chunk=\""));
    assert!(cmd.contains(" range=1-5"));
    assert!(cmd.contains("...(total 80 lines)..."));
}

#[test]
fn write_file_summary_omits_content_block() {
    let tool = WriteFileTool::new(
        FileToolConfig::new("/tmp"),
        Arc::new(NoopFileWriteAudit::default()),
    );
    let summary = tool.build_summary(&WriteFileOutput {
        cyfs_url: None,
        created: true,
        changed: true,
        bytes_written: 12,
        line_count: 2,
        file_path: "demo.txt".to_string(),
        operation: "create".to_string(),
        content_preview: "secret\nbody".to_string(),
        content_len: 12,
        bytes_after: 12,
    });

    assert_eq!(summary, "created demo.txt, wrote 12 bytes across 2 lines");
    assert!(!summary.contains("```content"));
    assert!(!summary.contains("secret"));
}

#[tokio::test]
async fn edit_file_replaces_unique_old_string() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("demo.txt");
    fs::write(&path, "alpha\nbeta\ngamma\n").await.unwrap();
    let tool = EditFileTool::new(
        FileToolConfig::new(dir.path()),
        Arc::new(NoopFileWriteAudit::default()),
    );
    let session = test_session();
    let ctx = ToolCtx::new(&session);

    let output = tool
        .execute(
            &ctx,
            EditFileArgs {
                path: "demo.txt".to_string(),
                old_string: "beta".to_string(),
                new_string: "delta".to_string(),
            },
        )
        .await
        .unwrap();

    assert!(output.changed);
    assert_eq!(output.line_no, Some(2));
    assert_eq!(
        fs::read_to_string(&path).await.unwrap(),
        "alpha\ndelta\ngamma\n"
    );
}

#[tokio::test]
async fn write_file_refuses_new_names_other_systems_cannot_store() {
    let dir = tempdir().unwrap();
    let tool = WriteFileTool::new(
        FileToolConfig::new(dir.path()),
        Arc::new(NoopFileWriteAudit::default()),
    );
    let session = test_session();
    let ctx = ToolCtx::new(&session);
    let write = |path: &str| WriteFileArgs {
        path: path.to_string(),
        content: "x\n".to_string(),
        mode: None,
    };

    let Err(err) = tool.execute(&ctx, write("aux.txt")).await else {
        panic!("aux.txt was created");
    };
    assert!(matches!(err, AgentToolError::InvalidArgs(_)), "{err}");
    let text = err.to_string();
    assert!(text.contains("`aux.txt`") && text.contains("R4"), "{text}");
    assert!(
        text.contains("device name") && text.contains("choose another name"),
        "{text}"
    );
    assert!(!dir.path().join("aux.txt").exists());

    let Err(err) = tool.execute(&ctx, write("plans/q4:draft/notes.md")).await else {
        panic!("q4:draft was created");
    };
    let text = err.to_string();
    assert!(text.contains("`q4:draft`") && text.contains("R2"), "{text}");
    assert!(!dir.path().join("plans").exists());

    let out = tool
        .execute(&ctx, write("报告/会議 メモ.md"))
        .await
        .unwrap();
    assert!(out.created);

    // A file that already has such a name is still written.
    #[cfg(unix)]
    {
        fs::write(dir.path().join("a:b.txt"), "old\n")
            .await
            .unwrap();
        let out = tool.execute(&ctx, write("a:b.txt")).await.unwrap();
        assert!(!out.created);
        assert_eq!(
            fs::read_to_string(dir.path().join("a:b.txt"))
                .await
                .unwrap(),
            "x\n"
        );
    }
}

#[tokio::test]
async fn edit_file_rejects_multiple_old_string_matches() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("demo.txt"), "same\nsame\n")
        .await
        .unwrap();
    let tool = EditFileTool::new(
        FileToolConfig::new(dir.path()),
        Arc::new(NoopFileWriteAudit::default()),
    );
    let session = test_session();
    let ctx = ToolCtx::new(&session);

    let err = tool
        .execute(
            &ctx,
            EditFileArgs {
                path: "demo.txt".to_string(),
                old_string: "same".to_string(),
                new_string: "other".to_string(),
            },
        )
        .await
        .unwrap_err();

    assert!(err.to_string().contains("match exactly once"));
}

#[tokio::test]
async fn read_file_refuses_binary_files() {
    let dir = tempdir().unwrap();
    let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x05\x00".repeat(64);
    fs::write(dir.path().join("shot.png"), &png).await.unwrap();
    fs::write(dir.path().join("notes.txt"), "中文\nline\n").await.unwrap();
    let tool = ReadFileTool::new(FileToolConfig::new(dir.path()));
    let session = test_session();
    let ctx = ToolCtx::new(&session);
    let read = |path: &str| ReadFileArgs {
        path: path.to_string(),
        range: None,
        first_chunk: None,
    };

    let Err(err) = tool.execute(&ctx, read("shot.png")).await else {
        panic!("a binary file was read as text");
    };
    assert!(matches!(err, AgentToolError::InvalidArgs(_)), "{err}");
    assert!(err.to_string().contains("binary file"), "{err}");
    assert!(err.to_string().contains("llm_understand_media"), "{err}");

    let out = tool.execute(&ctx, read("notes.txt")).await.unwrap();
    assert_eq!(out.content, "中文\nline\n");
}

#[tokio::test]
async fn edit_file_rejects_equal_new_string() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("demo.txt"), "same\n")
        .await
        .unwrap();
    let tool = EditFileTool::new(
        FileToolConfig::new(dir.path()),
        Arc::new(NoopFileWriteAudit::default()),
    );
    let session = test_session();
    let ctx = ToolCtx::new(&session);

    let err = tool
        .execute(
            &ctx,
            EditFileArgs {
                path: "demo.txt".to_string(),
                old_string: "same".to_string(),
                new_string: "same".to_string(),
            },
        )
        .await
        .unwrap_err();

    assert!(err.to_string().contains("must be different"));
}

#[test]
fn parse_line_range_json_formats() {
    assert_eq!(
        pr(json!({"start": 10, "end": 20}), 100).expect("parse"),
        Some((10, 20))
    );
    assert_eq!(
        pr(json!({"start": 10}), 100).expect("parse"),
        Some((10, 10))
    );
    assert_eq!(
        pr(json!({"start": -5}), 100).expect("parse"),
        Some((96, 100))
    );
    assert_eq!(
        pr(json!({"start": 10, "count": 5}), 100).expect("parse"),
        Some((10, 14))
    );
    assert_eq!(pr(json!([10, 20]), 100).expect("parse"), Some((10, 20)));
    assert_eq!(pr(json!([10]), 100).expect("parse"), Some((10, 10)));
    assert_eq!(pr(json!(10), 100).expect("parse"), Some((10, 10)));
}

#[test]
fn parse_line_range_errors_on_invalid_forms() {
    assert!(pr(json!("0"), 10).is_err());
    assert!(pr(json!("10,+0"), 10).is_err());
    assert!(pr(json!({"start": 1, "end": 2, "count": 3}), 10).is_err());
    assert!(pr(json!({"count": 3}), 10).is_err());
    assert!(pr(json!([1, 2, 3]), 10).is_err());
}
