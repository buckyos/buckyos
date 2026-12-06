use super::*;


use agent_tool::RuntimeContextSource;
use tempfile::tempdir;
use tokio::fs;
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpListener;

fn test_env(agent_env_root: PathBuf, current_dir: PathBuf) -> CliRuntimeEnv {
    let agent_env_root = canonicalize_or_normalize(agent_env_root, None);
    seed_agent_identity(&agent_env_root, "alice", "did:example:agent");
    let runtime_context = RuntimeContext::from_agent_root(
        agent_env_root.clone(),
        "session-test".to_string(),
        Some("test-token".to_string()),
        "trace-test".to_string(),
        RuntimeContextSource::StableEnv,
    )
    .expect("runtime context");
    CliRuntimeEnv {
        agent_env_root,
        has_agent_env: true,
        current_dir: canonicalize_or_normalize(current_dir, None),
        stdout_is_terminal: true,
        runtime_context,
        call_ctx: SessionRuntimeContext {
            trace_id: "trace-test".to_string(),
            agent_name: "did:example:agent".to_string(),
            behavior: "cli".to_string(),
            tool_call_index: 0,
            wakeup_id: "wakeup-test".to_string(),
            session_id: "session-test".to_string(),
            read_token_limit: DEFAULT_READ_TOKEN_LIMIT,
        },
    }
}

async fn read_json_http_request(stream: &mut tokio::net::TcpStream) -> (String, Json) {
    let mut request = Vec::new();
    let mut chunk = [0_u8; 1024];
    loop {
        let n = stream.read(&mut chunk).await.expect("read request");
        assert!(n > 0, "request ended before its body was complete");
        request.extend_from_slice(&chunk[..n]);

        let Some(header_end) = request.windows(4).position(|window| window == b"\r\n\r\n")
        else {
            continue;
        };
        let headers = String::from_utf8_lossy(&request[..header_end]);
        let content_length = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        let body_start = header_end + 4;
        if request.len() < body_start + content_length {
            continue;
        }

        let headers = headers.to_string();
        let body = serde_json::from_slice(&request[body_start..body_start + content_length])
            .expect("parse request body");
        return (headers, body);
    }
}

fn dev_test_env(agent_env_root: PathBuf, current_dir: PathBuf) -> CliRuntimeEnv {
    let agent_env_root = canonicalize_or_normalize(agent_env_root, None);
    let runtime_context = RuntimeContext::from_agent_root(
        agent_env_root.clone(),
        "session-test".to_string(),
        None,
        "trace-test".to_string(),
        RuntimeContextSource::DevFallback,
    )
    .expect("runtime context");
    CliRuntimeEnv {
        agent_env_root,
        has_agent_env: false,
        current_dir: canonicalize_or_normalize(current_dir, None),
        stdout_is_terminal: true,
        runtime_context,
        call_ctx: SessionRuntimeContext {
            trace_id: "trace-test".to_string(),
            agent_name: "did:example:agent".to_string(),
            behavior: "cli".to_string(),
            tool_call_index: 0,
            wakeup_id: "wakeup-test".to_string(),
            session_id: "session-test".to_string(),
            read_token_limit: DEFAULT_READ_TOKEN_LIMIT,
        },
    }
}

fn seed_agent_identity(agent_root: &Path, owner_user_id: &str, agent_id: &str) {
    std::fs::create_dir_all(agent_root).expect("create agent root");
    std::fs::write(
        agent_root.join("agent.toml"),
        format!(
            "[identity]\nowner_user_id = \"{}\"\nagent_id = \"{}\"\n",
            owner_user_id, agent_id
        ),
    )
    .expect("write agent identity");
}

#[tokio::test]
async fn read_file_alias_returns_structured_json() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path().join("agent");
    let cwd = root.join("workspace");
    fs::create_dir_all(&cwd)
        .await
        .expect("create workspace dir");
    fs::write(cwd.join("demo.txt"), "line-1\nline-2\n")
        .await
        .expect("write demo file");

    let output = execute(
        vec![
            OsString::from("/tmp/read_file"),
            OsString::from("demo.txt"),
            OsString::from("1-1"),
        ],
        test_env(root, cwd),
        None,
    )
    .await
    .expect("run read_file");

    assert_eq!(output.exit_code, EXIT_SUCCESS);
    let payload: Json = serde_json::from_str(&output.stdout).expect("parse json");
    assert_eq!(payload["status"], "success");
    assert_eq!(payload["cmd_name"], "read_file");
    let cmd_args = payload["cmd_args"].as_str().expect("cmd_args string");
    assert!(cmd_args.ends_with("/demo.txt range=1-1"));
    assert_eq!(payload["detail"]["content"], "line-1\n");
}

#[tokio::test]
async fn read_cli_is_the_session_read() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path().join("agent");
    let cwd = root.join("workspace");
    fs::create_dir_all(&cwd)
        .await
        .expect("create workspace dir");
    fs::write(cwd.join("demo.txt"), "line-1\nline-2\n")
        .await
        .expect("write demo file");

    for args in [vec!["demo.txt", "range=2-2"], vec!["uri=demo.txt", "offset=1", "limit=1"]] {
        let mut argv = vec![OsString::from("/tmp/agent_tool"), OsString::from("read")];
        argv.extend(args.iter().map(OsString::from));
        let output = execute(argv, test_env(root.clone(), cwd.clone()), None)
            .await
            .expect("run read");
        assert_eq!(output.exit_code, EXIT_SUCCESS, "{}", output.stdout);
        let payload: Json = serde_json::from_str(&output.stdout).expect("parse json");
        assert_eq!(payload["status"], "success");
        assert_eq!(payload["tool"], "read");
        assert_eq!(payload["detail"]["content"], "line-2\n", "{args:?} {}", output.stdout);
    }

    // An object URL goes to the object library: refused without a Zone, not found in one.
    let err = execute(
        vec![
            OsString::from("/tmp/agent_tool"),
            OsString::from("read"),
            OsString::from("obj://aiworkspace/ws_1"),
        ],
        test_env(root, cwd),
        None,
    )
    .await
    .expect_err("no such workspace");
    assert!(err.to_string().contains("obj://aiworkspace/ws_1"), "{err}");
}

#[tokio::test]
async fn object_xcall_cli_uses_route_config_and_local_http_adapter() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path().join("agent");
    let cwd = root.join("workspace");
    fs::create_dir_all(&cwd)
        .await
        .expect("create workspace dir");

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind local adapter");
    let endpoint = format!("http://{}", listener.local_addr().expect("local addr"));
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept request");
        let (headers, request) = read_json_http_request(&mut stream).await;
        assert!(headers.starts_with("POST /adapter/x-call "));
        assert_eq!(request["object"], "obj://demo/item");
        assert_eq!(request["action"], "reserve");
        assert_eq!(request["params"]["qty"], 2);
        assert_eq!(request["params"]["dry_run"], true);
        let body = r#"{"agent_tool_protocol":"1","status":"success","detail":{"reserved":true},"output":"ok"}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream
            .write_all(response.as_bytes())
            .await
            .expect("write response");
    });

    let config_path = temp.path().join("routes.toml");
    fs::write(
        &config_path,
        format!(
            r#"
version = 1

[[adapters]]
id = "local"
type = "local_http"
endpoint = "{endpoint}"

[[routes]]
id = "obj-local"
match_type = "scheme"
pattern = "obj"
adapter = "local"
methods = ["x_call"]
"#
        ),
    )
    .await
    .expect("write route config");

    let output = execute(
        vec![
            OsString::from("/tmp/agent_tool"),
            OsString::from("xcall"),
            OsString::from("--config"),
            OsString::from(config_path),
            OsString::from("obj://demo/item"),
            OsString::from("reserve"),
            OsString::from("--qty=2"),
            OsString::from("--dry_run=true"),
        ],
        test_env(root, cwd),
        None,
    )
    .await
    .expect("run object xcall");
    server.await.expect("server task");

    assert_eq!(output.exit_code, EXIT_SUCCESS);
    let payload: Json = serde_json::from_str(&output.stdout).expect("parse json");
    assert_eq!(payload["status"], "success");
    assert_eq!(payload["tool"], "xcall");
    assert_eq!(payload["cmd_name"], "xcall");
    assert_eq!(payload["detail"]["reserved"], true);
    assert_eq!(payload["output"], "ok");
}

#[tokio::test]
async fn write_and_edit_commands_update_file() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path().join("agent");
    let cwd = root.join("workspace");
    fs::create_dir_all(&cwd)
        .await
        .expect("create workspace dir");

    let write_output = execute(
        vec![
            OsString::from(MAIN_BINARY_NAME),
            OsString::from("write_file"),
            OsString::from("notes.txt"),
            OsString::from("--mode"),
            OsString::from("write"),
            OsString::from("--content-stdin"),
        ],
        test_env(root.clone(), cwd.clone()),
        Some("hello world\n".to_string()),
    )
    .await
    .expect("run write_file");
    assert_eq!(write_output.exit_code, EXIT_SUCCESS);

    let edit_output = execute(
        vec![
            OsString::from("/tmp/edit_file"),
            OsString::from("notes.txt"),
            OsString::from("--old-string"),
            OsString::from("world"),
            OsString::from("--new-string"),
            OsString::from("buckyos"),
        ],
        test_env(root.clone(), cwd.clone()),
        None,
    )
    .await
    .expect("run edit_file");
    assert_eq!(edit_output.exit_code, EXIT_SUCCESS);

    let content = fs::read_to_string(cwd.join("notes.txt"))
        .await
        .expect("read updated file");
    assert_eq!(content, "hello buckyos\n");
}

#[tokio::test]
async fn generic_help_lists_all_cli_tools() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path().join("agent");
    let output = execute(
        vec![OsString::from(MAIN_BINARY_NAME), OsString::from("--help")],
        dev_test_env(root.clone(), root),
        None,
    )
    .await
    .expect("run help");

    let payload: Json = serde_json::from_str(&output.stdout).expect("parse help json");
    assert_eq!(payload["status"], "success");
    assert_eq!(
        payload["detail"]["tools"].as_array().map(|v| v.len()),
        Some(TOOL_NAMES.len())
    );
}

#[tokio::test]
async fn agent_memory_set_get_remove_roundtrip() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path().join("agent");
    let cwd = root.join("workspace");
    fs::create_dir_all(&cwd)
        .await
        .expect("create workspace dir");

    // set
    let set_output = execute(
        vec![
            OsString::from("/tmp/agent-memory"),
            OsString::from("set"),
            OsString::from("/user/preference/style"),
            OsString::from("concise english"),
            OsString::from("--reason"),
            OsString::from("user conversation;c=1"),
        ],
        dev_test_env(root.clone(), cwd.clone()),
        None,
    )
    .await
    .expect("run agent-memory set");
    assert_eq!(set_output.exit_code, EXIT_SUCCESS);

    let item_dir = cwd.join(".opendan-cli").join("memory").join("item");
    assert!(
        fs::metadata(&item_dir).await.is_ok(),
        "free hints are materialized as canonical item JSON files"
    );
    // Inside a session shell the same write is refused: cognitions change
    // only through the consolidation of the self improvement goal.
    let refused = execute(
        vec![
            OsString::from("/tmp/agent-memory"),
            OsString::from("set"),
            OsString::from("/user/preference/other"),
            OsString::from("verbose"),
            OsString::from("--reason"),
            OsString::from("user conversation;c=2"),
        ],
        test_env(root.clone(), cwd.clone()),
        None,
    )
    .await
    .expect("run agent-memory set in a session");
    assert_ne!(refused.exit_code, EXIT_SUCCESS);
    assert!(refused.stderr.contains("administrative"), "{}", refused.stderr);
    let readable = execute(
        vec![
            OsString::from("/tmp/agent-memory"),
            OsString::from("list"),
        ],
        test_env(root.clone(), cwd.clone()),
        None,
    )
    .await
    .expect("run agent-memory list in a session");
    assert_eq!(readable.exit_code, EXIT_SUCCESS);

    // get echoes content directly (no envelope, per §4.5)
    let get_output = execute(
        vec![
            OsString::from("/tmp/agent-memory"),
            OsString::from("get"),
            OsString::from("/user/preference/style"),
        ],
        dev_test_env(root.clone(), cwd.clone()),
        None,
    )
    .await
    .expect("run agent-memory get");
    assert_eq!(get_output.exit_code, EXIT_SUCCESS);
    assert_eq!(get_output.stdout, "concise english");

    // remove
    let remove_output = execute(
        vec![
            OsString::from("/tmp/agent-memory"),
            OsString::from("remove"),
            OsString::from("/user/preference/style"),
            OsString::from("--reason"),
            OsString::from("user removed"),
        ],
        dev_test_env(root.clone(), cwd.clone()),
        None,
    )
    .await
    .expect("run agent-memory remove");
    assert_eq!(remove_output.exit_code, EXIT_SUCCESS);

    // get after remove → exit 1
    let get_after = execute(
        vec![
            OsString::from("/tmp/agent-memory"),
            OsString::from("get"),
            OsString::from("/user/preference/style"),
        ],
        dev_test_env(root.clone(), cwd),
        None,
    )
    .await
    .expect("run agent-memory get-after-remove");
    assert_eq!(get_after.exit_code, 1);
}

#[tokio::test]
async fn agent_memory_set_form_b_reads_stdin() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path().join("agent");
    let cwd = root.join("workspace");
    fs::create_dir_all(&cwd)
        .await
        .expect("create workspace dir");

    let body = "Importance: 3\nExpired-At: 2030-01-01T00:00:00Z\n\nbody text";
    let output = execute(
        vec![
            OsString::from("/tmp/agent-memory"),
            OsString::from("set"),
            OsString::from("/user/note"),
            OsString::from("--reason"),
            OsString::from("user conversation;c=1"),
        ],
        dev_test_env(root.clone(), cwd),
        Some(body.to_string()),
    )
    .await
    .expect("run agent-memory set form B");
    assert_eq!(output.exit_code, EXIT_SUCCESS);

    let get_output = execute(
        vec![
            OsString::from("/tmp/agent-memory"),
            OsString::from("get"),
            OsString::from("/user/note"),
        ],
        dev_test_env(root.clone(), root.join("workspace")),
        None,
    )
    .await
    .expect("get stored stdin content");
    assert_eq!(get_output.exit_code, EXIT_SUCCESS);
    assert_eq!(get_output.stdout, body);
}

#[tokio::test]
async fn agent_memory_load_emits_size_prefixed_records() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path().join("agent");
    let cwd = root.join("workspace");
    fs::create_dir_all(&cwd)
        .await
        .expect("create workspace dir");

    execute(
        vec![
            OsString::from("/tmp/agent-memory"),
            OsString::from("set"),
            OsString::from("/user/dental"),
            OsString::from("Dental followup at 10am"),
            OsString::from("--reason"),
            OsString::from("user conversation;c=1"),
        ],
        dev_test_env(root.clone(), cwd.clone()),
        None,
    )
    .await
    .expect("seed");

    let load_output = execute(
        vec![
            OsString::from("/tmp/agent-memory"),
            OsString::from("load"),
            OsString::from("dental"),
        ],
        dev_test_env(root.clone(), cwd),
        None,
    )
    .await
    .expect("run agent-memory load");
    assert_eq!(load_output.exit_code, EXIT_SUCCESS);
    assert!(load_output.stdout.contains("ITEM item_"));
    assert!(load_output.stdout.contains("KIND free\n"));
    assert!(load_output.stdout.contains("---\n"));
    assert!(load_output.stdout.contains("\nEND\n"));
    assert!(load_output.stdout.contains("MATCHED tag:dental"));
}

#[tokio::test]
async fn agent_memory_list_returns_keys_per_line() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path().join("agent");
    let cwd = root.join("workspace");
    fs::create_dir_all(&cwd)
        .await
        .expect("create workspace dir");

    for k in ["/user/a", "/user/b", "/kb/c"] {
        execute(
            vec![
                OsString::from("/tmp/agent-memory"),
                OsString::from("set"),
                OsString::from(k),
                OsString::from("x"),
                OsString::from("--reason"),
                OsString::from("r"),
            ],
            dev_test_env(root.clone(), cwd.clone()),
            None,
        )
        .await
        .expect("seed");
    }

    let output = execute(
        vec![
            OsString::from("/tmp/agent-memory"),
            OsString::from("list"),
            OsString::from("/user/"),
        ],
        dev_test_env(root.clone(), cwd),
        None,
    )
    .await
    .expect("run agent-memory list");
    assert_eq!(output.exit_code, EXIT_SUCCESS);
    assert_eq!(output.stdout, "/user/a\n/user/b\n");
}

#[tokio::test]
async fn agent_memory_set_missing_reason_returns_invalid_args() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path().join("agent");
    let cwd = root.join("workspace");
    fs::create_dir_all(&cwd)
        .await
        .expect("create workspace dir");

    let result = execute(
        vec![
            OsString::from("/tmp/agent-memory"),
            OsString::from("set"),
            OsString::from("/user/k"),
            OsString::from("v"),
        ],
        dev_test_env(root, cwd),
        None,
    )
    .await;
    let err = result.expect_err("set without --reason must fail at parse");
    assert!(matches!(err, AgentToolError::InvalidArgs(_)));
}

#[test]
fn invocation_names_route_to_this_cli_only_when_it_serves_them() {
    for name in ["agent_tool", "read_file", "agent-memory", "dcrontab"] {
        assert!(handles_invocation_name(name), "{name}");
    }
    // The multi-call `opendan` executable keeps these for itself.
    for name in ["opendan", "xagent", "llm_understand_media", ""] {
        assert!(!handles_invocation_name(name), "{name}");
    }
}

#[test]
fn llm_understand_media_runs_as_a_subcommand_or_under_its_own_name() {
    let os = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
    let want = Some(vec!["a.png".to_string(), "--ask".to_string()]);
    assert_eq!(llm_understand_media_args(&os(&["agent_tool", "llm_understand_media", "a.png", "--ask"])), want);
    #[cfg(windows)]
    assert_eq!(
        llm_understand_media_args(&os(&[r"C:\s\.runtime\bin\llm_understand_media.exe", "a.png", "--ask"])),
        want
    );
    assert_eq!(llm_understand_media_args(&os(&["/s/.runtime/bin/llm_understand_media", "a.png", "--ask"])), want);
    assert_eq!(llm_understand_media_args(&os(&["agent_tool", "read_file", "llm_understand_media"])), None);
}

#[test]
fn agent_memory_load_parser_splits_tags_and_flags() {
    let parsed = parse_agent_memory_cli_command(
        "agent-memory".into(),
        &[
            "load".into(),
            "dental,phone case,reminder".into(),
            "--max-records".into(),
            "10".into(),
            "--max-bytes=4096".into(),
        ],
    )
    .expect("parse load");
    match parsed {
        ParsedCommand::AgentMemory {
            invocation:
                AgentMemoryInvocation {
                    verb:
                        AgentMemoryVerb::Load {
                            tags,
                            max_records,
                            max_bytes,
                            ..
                        },
                    ..
                },
            ..
        } => {
            assert_eq!(tags, vec!["dental", "phone case", "reminder"]);
            assert_eq!(max_records, Some(10));
            assert_eq!(max_bytes, Some(4096));
        }
        other => panic!("unexpected parsed command: {other:?}"),
    }
}

#[test]
fn agent_memory_root_override_resolves_relative_to_cwd() {
    let parsed = parse_agent_memory_cli_command(
        "agent-memory".into(),
        &["--root".into(), "/tmp/custom-root".into(), "init".into()],
    )
    .expect("parse init with --root");
    match parsed {
        ParsedCommand::AgentMemory {
            invocation:
                AgentMemoryInvocation {
                    root_override,
                    verb: AgentMemoryVerb::Init,
                    ..
                },
            ..
        } => {
            assert_eq!(root_override, Some(PathBuf::from("/tmp/custom-root")));
        }
        other => panic!("unexpected parsed command: {other:?}"),
    }
}

#[test]
fn parse_check_task_alias_accepts_positional_task_id() {
    let parsed = parse_command(
        &[OsString::from("/tmp/check_task"), OsString::from("42")],
        Path::new("/tmp"),
    )
    .expect("parse check_task");

    match parsed {
        ParsedCommand::CheckTask { tool_name, task_id } => {
            assert_eq!(tool_name, TOOL_CHECK_TASK);
            assert_eq!(task_id, "42");
        }
        other => panic!("unexpected parsed command: {other:?}"),
    }
}

#[test]
fn parse_cancel_task_subcommand_accepts_recursive_flag() {
    let parsed = parse_command(
        &[
            OsString::from(MAIN_BINARY_NAME),
            OsString::from(TOOL_CANCEL_TASK),
            OsString::from("--recursive"),
            OsString::from("task_id=7"),
        ],
        Path::new("/tmp"),
    )
    .expect("parse cancel_task");

    match parsed {
        ParsedCommand::CancelTask {
            tool_name,
            task_id,
            recursive,
        } => {
            assert_eq!(tool_name, TOOL_CANCEL_TASK);
            assert_eq!(task_id, "7");
            assert!(recursive);
        }
        other => panic!("unexpected parsed command: {other:?}"),
    }
}

#[test]
fn parse_finish_task_subcommand_accepts_task_id() {
    let parsed = parse_command(
        &[
            OsString::from(MAIN_BINARY_NAME),
            OsString::from(TOOL_FINISH_TASK),
            OsString::from("task_id=9"),
        ],
        Path::new("/tmp"),
    )
    .expect("parse finish_task");

    match parsed {
        ParsedCommand::FinishTask {
            tool_name,
            task_id,
            outcome,
            message,
        } => {
            assert_eq!(tool_name, TOOL_FINISH_TASK);
            assert_eq!(task_id, "9");
            assert_eq!(outcome, FinishTaskOutcome::Completed);
            assert_eq!(message, None);
        }
        other => panic!("unexpected parsed command: {other:?}"),
    }
}

#[test]
fn parse_finish_task_failed_accepts_message() {
    let parsed = parse_command(
        &[
            OsString::from(MAIN_BINARY_NAME),
            OsString::from(TOOL_FINISH_TASK),
            OsString::from("9"),
            OsString::from("failed"),
            OsString::from("--message"),
            OsString::from("cannot route task"),
        ],
        Path::new("/tmp"),
    )
    .expect("parse finish_task failed");

    match parsed {
        ParsedCommand::FinishTask {
            tool_name,
            task_id,
            outcome,
            message,
        } => {
            assert_eq!(tool_name, TOOL_FINISH_TASK);
            assert_eq!(task_id, "9");
            assert_eq!(outcome, FinishTaskOutcome::Failed);
            assert_eq!(message.as_deref(), Some("cannot route task"));
        }
        other => panic!("unexpected parsed command: {other:?}"),
    }
}

#[tokio::test]
async fn read_file_without_agent_env_has_no_scope_limit() {
    let temp = tempdir().expect("create tempdir");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&outside)
        .await
        .expect("create outside dir");
    fs::write(outside.join("demo.txt"), "free\n")
        .await
        .expect("write outside file");

    let output = execute(
        vec![
            OsString::from("/tmp/read_file"),
            OsString::from(outside.join("demo.txt")),
        ],
        dev_test_env(temp.path().join("cwd"), temp.path().join("cwd")),
        None,
    )
    .await
    .expect("run read_file");

    let payload: Json = serde_json::from_str(&output.stdout).expect("parse json");
    assert_eq!(payload["status"], "success");
    assert_eq!(payload["detail"]["content"], "free\n");
}

#[tokio::test]
async fn read_file_with_agent_env_has_no_scope_limit() {
    let temp = tempdir().expect("create tempdir");
    let agent_root = temp.path().join("agent");
    let cwd = temp.path().join("workspace");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&agent_root).await.expect("create agent");
    fs::create_dir_all(&cwd).await.expect("create cwd");
    fs::create_dir_all(&outside)
        .await
        .expect("create outside dir");
    fs::write(outside.join("demo.txt"), "free\n")
        .await
        .expect("write outside file");

    let output = execute(
        vec![
            OsString::from("/tmp/read_file"),
            OsString::from(outside.join("demo.txt")),
        ],
        test_env(agent_root, cwd),
        None,
    )
    .await
    .expect("run read_file");

    let payload: Json = serde_json::from_str(&output.stdout).expect("parse json");
    assert_eq!(payload["status"], "success");
    assert_eq!(payload["detail"]["content"], "free\n");
}

#[tokio::test]
async fn glob_with_agent_env_has_no_scope_limit() {
    let temp = tempdir().expect("create tempdir");
    let agent_root = temp.path().join("agent");
    let cwd = temp.path().join("workspace");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&agent_root).await.expect("create agent");
    fs::create_dir_all(&cwd).await.expect("create cwd");
    fs::create_dir_all(&outside)
        .await
        .expect("create outside dir");
    fs::write(outside.join("demo.txt"), "free\n")
        .await
        .expect("write outside file");

    let output = execute(
        vec![
            OsString::from("/tmp/Glob"),
            OsString::from("pattern=*.txt"),
            OsString::from(format!("path={}", outside.display())),
        ],
        test_env(agent_root, cwd),
        None,
    )
    .await
    .expect("run Glob");

    let payload: Json = serde_json::from_str(&output.stdout).expect("parse json");
    assert_eq!(payload["status"], "success");
    assert_eq!(payload["detail"]["numFiles"], 1);
}

#[tokio::test]
async fn grep_with_agent_env_has_no_scope_limit() {
    let temp = tempdir().expect("create tempdir");
    let agent_root = temp.path().join("agent");
    let cwd = temp.path().join("workspace");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&agent_root).await.expect("create agent");
    fs::create_dir_all(&cwd).await.expect("create cwd");
    fs::create_dir_all(&outside)
        .await
        .expect("create outside dir");
    fs::write(outside.join("demo.txt"), "free\n")
        .await
        .expect("write outside file");

    let output = execute(
        vec![
            OsString::from("/tmp/Grep"),
            OsString::from("pattern=free"),
            OsString::from(format!("path={}", outside.display())),
        ],
        test_env(agent_root, cwd),
        None,
    )
    .await
    .expect("run Grep");

    let payload: Json = serde_json::from_str(&output.stdout).expect("parse json");
    assert_eq!(payload["status"], "success");
    assert_eq!(payload["detail"]["numFiles"], 1);
}

#[tokio::test]
async fn read_file_without_agent_env_and_without_tty_returns_plain_text() {
    let temp = tempdir().expect("create tempdir");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&outside)
        .await
        .expect("create outside dir");
    fs::write(outside.join("demo.txt"), "free\n")
        .await
        .expect("write outside file");

    let output = execute(
        vec![
            OsString::from("/tmp/read_file"),
            OsString::from(outside.join("demo.txt")),
        ],
        {
            let mut env = dev_test_env(temp.path().join("cwd"), temp.path().join("cwd"));
            env.stdout_is_terminal = false;
            env
        },
        None,
    )
    .await
    .expect("run read_file");

    assert_eq!(output.exit_code, EXIT_SUCCESS);
    assert_eq!(output.stdout, "free\n");
    assert!(output.stderr.is_empty());
}
