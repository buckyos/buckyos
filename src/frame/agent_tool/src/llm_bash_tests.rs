use super::*;

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use crate::AgentToolPendingReason;
use tempfile::tempdir;

fn ctx() -> SessionRuntimeContext {
    SessionRuntimeContext {
        trace_id: "t".into(),
        agent_name: "a".into(),
        behavior: "b".into(),
        tool_call_index: 0,
        wakeup_id: "w".into(),
        session_id: "s".into(),
        read_token_limit: crate::DEFAULT_READ_TOKEN_LIMIT,
    }
}

fn ws() -> (tempfile::TempDir, PathBuf) {
    let dir = tempdir().expect("tempdir");
    let workspace = dir.path().join("workspace");
    fs::create_dir_all(&workspace).expect("mkdir workspace");
    (dir, workspace)
}

#[cfg(windows)]
fn powershell_child(script: &str) -> String {
    use base64::Engine;
    let bytes: Vec<u8> = script
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    format!("Start-Process -FilePath (Get-Process -Id $PID).Path -ArgumentList '-NoLogo -NoProfile -NonInteractive -EncodedCommand {encoded}' -WindowStyle Hidden -PassThru")
}

#[cfg(unix)]
fn write_shim(path: &Path, stdout: &str, exit_code: i32) {
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' '{}'\nexit {}\n",
        stdout.replace('\'', "'\\''"),
        exit_code
    );
    fs::write(path, script).expect("write shim");
    let mut perms = fs::metadata(path).expect("meta").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

#[cfg(unix)]
fn shell_with_overlay(workspace: PathBuf, bin_dir: PathBuf) -> ShellTool {
    let cfg = LlmBashConfig::local_workspace(workspace)
        .with_overlay(BinOverlayConfig::local(bin_dir));
    ShellTool::new(cfg)
}

#[tokio::test]
async fn local_pwd_runs_inside_workspace() {
    let (_dir, workspace) = ws();
    let tool = ShellTool::local_workspace(workspace.clone());

    let result = tool
        .call(&ctx(), json!({ "command": if cfg!(windows) { "[Console]::Write((Get-Location).ProviderPath)" } else { "pwd" } }))
        .await
        .expect("call ok");

    assert_eq!(result.status, AgentToolStatus::Success);
    assert_eq!(result.details["exit_code"], 0);
    let stdout = result.details["stdout"].as_str().unwrap().trim();
    let canonical_ws = fs::canonicalize(&workspace).expect("canonicalize");
    let canonical_stdout = fs::canonicalize(Path::new(stdout)).expect("canonicalize stdout");
    assert_eq!(canonical_stdout, canonical_ws);
    assert_eq!(result.details["engine"], LOCAL_ENGINE);
    assert_eq!(result.details["runtime"], "native");
}

#[tokio::test]
async fn bin_overlay_shadows_system_path() {
    let (dir, workspace) = ws();
    let bin_dir = dir.path().join("bin 中文 ' space");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");

    let unique_path = bin_dir.join(if cfg!(windows) {
        "llm_bash_overlay_probe.ps1"
    } else {
        "llm_bash_overlay_probe"
    });
    fs::write(
        &unique_path,
        if cfg!(windows) {
            "Write-Output UNIQUE_HIT\n"
        } else {
            "#!/bin/sh\necho UNIQUE_HIT\n"
        },
    )
    .expect("write unique shim");
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(&unique_path).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&unique_path, perms).expect("chmod");
    }

    let cat_shim = bin_dir.join(if cfg!(windows) { "whoami.ps1" } else { "cat" });
    fs::write(
        &cat_shim,
        if cfg!(windows) {
            "Write-Output SHIM_CAT_WINS\n"
        } else {
            "#!/bin/sh\necho SHIM_CAT_WINS\n"
        },
    )
    .expect("write cat shim");
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(&cat_shim).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&cat_shim, perms).expect("chmod");
    }

    let cfg = LlmBashConfig::local_workspace(workspace.clone())
        .with_overlay(BinOverlayConfig::local(bin_dir.clone()));
    let tool = ShellTool::new(cfg);

    let unique_result = tool
        .call(&ctx(), json!({ "command": "llm_bash_overlay_probe" }))
        .await
        .expect("call ok");
    let unique_stdout = unique_result.details["stdout"].as_str().unwrap();
    assert!(
        unique_stdout.contains("UNIQUE_HIT"),
        "overlay shim not found, got: {unique_stdout}"
    );

    let shadow_result = tool
        .call(
            &ctx(),
            json!({ "command": if cfg!(windows) { "whoami" } else { "cat /dev/null" } }),
        )
        .await
        .expect("call ok");
    let shadow_stdout = shadow_result.details["stdout"].as_str().unwrap();
    assert!(
        shadow_stdout.contains("SHIM_CAT_WINS"),
        "overlay should win over system cat, got: {shadow_stdout}"
    );
    #[cfg(windows)]
    {
        let plain_tool = ShellTool::local_workspace(workspace);
        let result = plain_tool
            .call(&ctx(), json!({ "command": "llm_bash_overlay_probe", "env": { "PATH": bin_dir } }))
            .await
            .expect("call ok");
        assert!(result.details["stdout"].as_str().unwrap().contains("UNIQUE_HIT"), "{result:?}");
    }
}

#[tokio::test]
#[cfg(unix)]
async fn forwards_inner_builtin_envelope() {
    let (dir, workspace) = ws();
    let bin_dir = dir.path().join("bin");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    write_shim(
        &bin_dir.join("fake_tool"),
        r#"{"agent_tool_protocol":"1","status":"success","cmd_name":"fake_tool","detail":{"x":1}}"#,
        0,
    );
    let tool = shell_with_overlay(workspace, bin_dir);

    let result = tool
        .call(&ctx(), json!({ "command": "fake_tool arg1" }))
        .await
        .expect("call ok");

    assert_eq!(result.status, AgentToolStatus::Success);
    assert_eq!(result.cmd_name.as_deref(), Some("fake_tool"));
    assert_eq!(result.details["x"], 1);
    assert_eq!(result.output, None);
}

#[tokio::test]
#[cfg(unix)]
async fn forwards_inner_pending_envelope() {
    let (dir, workspace) = ws();
    let bin_dir = dir.path().join("bin");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    write_shim(
        &bin_dir.join("fake_tool"),
        r#"{"agent_tool_protocol":"1","status":"pending","cmd_name":"fake_tool","task_id":"42","pending_reason":"long_running","check_after":3,"detail":{"queued":true}}"#,
        0,
    );
    let tool = shell_with_overlay(workspace, bin_dir);

    let result = tool
        .call(&ctx(), json!({ "command": "fake_tool start" }))
        .await
        .expect("call ok");

    assert_eq!(result.status, AgentToolStatus::Pending);
    assert_eq!(result.task_id.as_deref(), Some("42"));
    assert_eq!(
        result.pending_reason.as_deref(),
        Some(AgentToolPendingReason::LongRunning.as_str())
    );
    assert_eq!(result.check_after, Some(3));
    assert_eq!(result.details["queued"], true);
}

#[tokio::test]
#[cfg(unix)]
async fn plain_bash_protocol_stdout_is_forwarded() {
    let (_dir, workspace) = ws();
    let tool = ShellTool::local_workspace(workspace);

    let result = tool
        .call(
            &ctx(),
            json!({ "command": "echo '{\"agent_tool_protocol\":\"1\",\"status\":\"success\",\"cmd_name\":\"echo_protocol\",\"detail\":{\"x\":1}}'" }),
        )
        .await
        .expect("call ok");

    assert_eq!(result.status, AgentToolStatus::Success);
    assert_eq!(result.cmd_name.as_deref(), Some("echo_protocol"));
    assert_eq!(result.details["x"], 1);
    assert_eq!(result.output, None);
}

#[tokio::test]
#[cfg(unix)]
async fn plain_bash_non_protocol_json_is_not_forwarded() {
    let (_dir, workspace) = ws();
    let tool = ShellTool::local_workspace(workspace);

    let result = tool
        .call(
            &ctx(),
            json!({ "command": "echo '{\"status\":\"success\"}'" }),
        )
        .await
        .expect("call ok");

    assert_eq!(result.cmd_name.as_deref(), Some(TOOL_SHELL));
    assert_eq!(
        result.details["stdout"].as_str().unwrap().trim(),
        r#"{"status":"success"}"#
    );
    assert_eq!(
        result.output.as_deref().unwrap_or_default().trim(),
        r#"{"status":"success"}"#
    );
}

#[tokio::test]
#[cfg(unix)]
async fn compound_command_is_not_forwarded() {
    let (dir, workspace) = ws();
    let bin_dir = dir.path().join("bin");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    write_shim(
        &bin_dir.join("fake_tool"),
        r#"{"agent_tool_protocol":"1","status":"success","cmd_name":"fake_tool","detail":{"x":1}}"#,
        0,
    );
    let tool = shell_with_overlay(workspace, bin_dir);

    let result = tool
        .call(&ctx(), json!({ "command": "fake_tool args | cat" }))
        .await
        .expect("call ok");

    assert_eq!(result.cmd_name.as_deref(), Some(TOOL_SHELL));
    assert_eq!(result.details["exit_code"], 0);
    assert!(result
        .output
        .as_deref()
        .unwrap_or_default()
        .contains("fake_tool"));
}

#[tokio::test]
#[cfg(unix)]
async fn non_zero_exit_with_inner_envelope() {
    let (dir, workspace) = ws();
    let bin_dir = dir.path().join("bin");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    write_shim(
        &bin_dir.join("fake_tool"),
        r#"{"agent_tool_protocol":"1","status":"error","cmd_name":"fake_tool","detail":{"failed":true}}"#,
        1,
    );
    let tool = shell_with_overlay(workspace, bin_dir);

    let result = tool
        .call(&ctx(), json!({ "command": "fake_tool fail" }))
        .await
        .expect("call ok");

    assert_eq!(result.status, AgentToolStatus::Error);
    assert_eq!(result.return_code, Some(1));
    assert_eq!(result.cmd_name.as_deref(), Some("fake_tool"));
    assert_eq!(result.details["failed"], true);
}

#[tokio::test]
async fn cwd_outside_workspace_rejected() {
    let (dir, workspace) = ws();
    let outside = dir.path().join("outside");
    fs::create_dir_all(&outside).expect("mkdir outside");
    let tool = ShellTool::local_workspace(workspace);

    let err = tool
        .call(
            &ctx(),
            json!({
                "command": "pwd",
                "cwd": outside.to_string_lossy().to_string()
            }),
        )
        .await
        .expect_err("should reject");
    assert!(matches!(err, AgentToolError::InvalidArgs(_)), "got {err:?}");
}

#[tokio::test]
async fn invalid_env_key_rejected() {
    let (_dir, workspace) = ws();
    let tool = ShellTool::local_workspace(workspace);

    let err = tool
        .call(
            &ctx(),
            json!({
                "command": "true",
                "env": { "1BAD": "value" }
            }),
        )
        .await
        .expect_err("should reject");
    assert!(matches!(err, AgentToolError::InvalidArgs(_)), "got {err:?}");
}

#[tokio::test]
async fn allow_env_false_rejects_env_arg() {
    let (_dir, workspace) = ws();
    let cfg = LlmBashConfig::local_workspace(workspace).with_allow_env(false);
    let tool = ShellTool::new(cfg);

    let err = tool
        .call(
            &ctx(),
            json!({
                "command": "true",
                "env": { "FOO": "bar" }
            }),
        )
        .await
        .expect_err("should reject");
    assert!(matches!(err, AgentToolError::InvalidArgs(_)));
}

#[tokio::test]
async fn non_zero_exit_is_error_with_exit_code() {
    let (_dir, workspace) = ws();
    let tool = ShellTool::local_workspace(workspace);

    let commands = if cfg!(windows) {
        vec![
            "exit 7",
            "& powershell.exe -NoLogo -NoProfile -NonInteractive -Command 'exit 7'",
        ]
    } else {
        vec!["exit 7"]
    };
    for command in commands {
        let result = tool
            .call(&ctx(), json!({ "command": command }))
            .await
            .expect("call ok despite non-zero exit");
        assert_eq!(result.status, AgentToolStatus::Error);
        assert_eq!(result.details["exit_code"], 7);
        assert_eq!(result.return_code, Some(7));
        assert!(
            result.title.contains("=> error"),
            "failed command title must not say success: {}",
            result.title
        );
    }
}

#[tokio::test]
async fn timeout_returns_error_with_partial_output() {
    let (_dir, workspace) = ws();
    let cfg = LlmBashConfig::local_workspace(workspace)
        .with_default_timeout_ms(if cfg!(windows) { 2500 } else { 300 })
        .with_max_timeout_ms(if cfg!(windows) { 3000 } else { 500 });
    let tool = ShellTool::new(cfg);

    let started = Instant::now();
    let result = tool
        .call(&ctx(), json!({ "command": "echo started; sleep 5" }))
        .await
        .expect("timeout is reported as a tool result");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(result.status, AgentToolStatus::Error);
    assert_eq!(result.details["timed_out"], true);
    assert_eq!(result.return_code, Some(TIMEOUT_EXIT_CODE));
    assert!(result.summary.contains("timed out"), "{}", result.summary);
    assert!(result.output.as_deref().unwrap_or("").contains("started"));
}

#[tokio::test]
async fn timeout_kills_child_processes() {
    let (_dir, workspace) = ws();
    let marker = workspace.join("survived");
    let cfg = LlmBashConfig::local_workspace(workspace.clone())
        .with_default_timeout_ms(if cfg!(windows) { 2500 } else { 300 })
        .with_max_timeout_ms(if cfg!(windows) { 3000 } else { 500 });
    let tool = ShellTool::new(cfg);

    #[cfg(not(windows))]
    let command = "(sleep 1; touch survived) & wait".to_string();
    #[cfg(windows)]
    let command = format!("$child = {}; $child.WaitForExit()", powershell_child("Start-Sleep -Seconds 4; [IO.File]::WriteAllText((Join-Path (Get-Location).ProviderPath 'survived'), 'yes')"));
    let result = tool
        .call(&ctx(), json!({ "command": command }))
        .await
        .expect("call ok");
    assert_eq!(result.details["timed_out"], true);
    tokio::time::sleep(Duration::from_millis(if cfg!(windows) {
        4500
    } else {
        1500
    }))
    .await;
    assert!(!marker.exists(), "child of timed-out command kept running");
}

#[tokio::test]
async fn background_job_does_not_block_and_survives_the_call() {
    let (_dir, workspace) = ws();
    let marker = workspace.join("bg-done");
    let cfg = LlmBashConfig::local_workspace(workspace.clone()).with_default_timeout_ms(20_000);
    let tool = ShellTool::new(cfg);
    #[cfg(not(windows))]
    let command =
        "echo hi; nohup \"$BASH\" -c 'sleep 1; touch bg-done' >/dev/null 2>&1 &".to_string();
    #[cfg(windows)]
    let command = format!("$null = {}; Write-Output hi", powershell_child("Start-Sleep -Seconds 1; [IO.File]::WriteAllText((Join-Path (Get-Location).ProviderPath 'bg-done'), 'yes')"));

    let started = Instant::now();
    let result = tool
        .call(&ctx(), json!({ "command": command }))
        .await
        .expect("call ok");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(result.status, AgentToolStatus::Success);
    assert_eq!(result.details["timed_out"], false);
    assert!(result.output.as_deref().unwrap_or("").contains("hi"));
    tokio::time::sleep(Duration::from_millis(if cfg!(windows) {
        3000
    } else {
        1800
    }))
    .await;
    assert!(
        marker.exists(),
        "a process the command left behind is not killed"
    );
}

#[test]
fn xml_string_timeout_is_honored() {
    let (_dir, workspace) = ws();
    let cfg = LlmBashConfig::local_workspace(workspace)
        .with_default_timeout_ms(5_000)
        .with_max_timeout_ms(200);
    let tool = ShellTool::new(cfg);

    assert_eq!(
        tool.parse_timeout(Some(&Json::String("120".to_string())))
            .expect("XML string timeout must be accepted"),
        120
    );
}

#[test]
fn unlimited_wait_mode_accepts_zero() {
    let (_dir, workspace) = ws();
    let cfg = LlmBashConfig::local_workspace(workspace).with_max_timeout_ms(0);
    let tool = ShellTool::new(cfg);
    assert_eq!(tool.parse_timeout(Some(&json!(0))).unwrap(), 0);
    assert_eq!(
        tool.parse_timeout(Some(&json!(10_000_000))).unwrap(),
        10_000_000
    );
    assert!(tool.spec().args_schema["properties"]["timeout_ms"]["maximum"].is_null());
}

#[test]
fn spec_follows_mode_and_runtime() {
    let (_dir, workspace) = ws();
    let spec = ShellTool::local_workspace(workspace.clone()).spec();
    assert_eq!(spec.name, TOOL_SHELL);
    assert_eq!(
        spec.args_schema["properties"]["timeout_ms"]["maximum"],
        DEFAULT_MAX_TIMEOUT_MS
    );
    assert!(spec.args_schema["properties"]["wait_ms"].is_null());
    assert!(spec.description.contains("child process of this executor"));
    if cfg!(windows) {
        assert!(spec.description.contains("PowerShell"));
        assert!(spec.description.contains("Start-Process"));
        assert!(!spec.description.contains("nohup"));
    }

    let cfg = LlmBashConfig::local_workspace(workspace)
        .with_default_timeout_ms(90_000)
        .with_max_timeout_ms(120_000)
        .with_runtime_note(ShellRuntimeNote {
            kind: "remote_ssh".into(),
            target: "build-host".into(),
            os: String::new(),
        });
    let spec = ShellTool::new(cfg).spec();
    assert!(spec.description.contains("Default timeout 90s, max 120s"));
    assert!(spec.description.contains("remote host `build-host`"));
    assert!(spec.description.contains("bash"));

    for (os, language) in [("windows", "PowerShell"), ("linux", "bash")] {
        let (_dir, workspace) = ws();
        let cfg = LlmBashConfig::local_workspace(workspace).with_runtime_note(ShellRuntimeNote {
            kind: "remote_node".into(),
            target: "did:web:pc.test.buckyos.io".into(),
            os: os.into(),
        });
        let spec = ShellTool::new(cfg).spec();
        assert!(spec.description.contains(&format!("with {language} syntax")), "{os}");
    }
    assert!(spec.usage.unwrap_or_default().contains("timeout_ms=90000"));
}

#[tokio::test]
async fn output_truncated_flag_is_set() {
    let (_dir, workspace) = ws();
    let cfg = LlmBashConfig::local_workspace(workspace).with_max_output_bytes(32);
    let tool = ShellTool::new(cfg);

    let result = tool
        .call(
            &ctx(),
            json!({ "command": if cfg!(windows) { "[Console]::Write(('abcdefghij' * 200))" } else { "for i in $(seq 1 200); do echo -n abcdefghij; done" } }),
        )
        .await
        .expect("call ok");
    assert_eq!(result.details["output_truncated"], true);
    let output = result.details["output"].as_str().unwrap();
    assert!(output.contains("bytes omitted"), "{output}");
    assert!(
        output.len() <= 32 + 64,
        "output should be truncated, got {} bytes",
        output.len()
    );
}

#[tokio::test]
async fn truncation_keeps_head_and_tail() {
    let (_dir, workspace) = ws();
    let cfg = LlmBashConfig::local_workspace(workspace).with_max_output_bytes(64);
    let tool = ShellTool::new(cfg);

    let result = tool
        .call(
            &ctx(),
            json!({ "command": if cfg!(windows) { "Write-Output BEGIN; 1..2000; Write-Output FINAL_LINE" } else { "echo BEGIN; seq 1 2000; echo FINAL_LINE" } }),
        )
        .await
        .expect("call ok");
    let output = result.output.as_deref().unwrap_or("");
    assert!(output.starts_with("BEGIN"), "{output}");
    assert!(output.trim_end().ends_with("FINAL_LINE"), "{output}");
    assert_eq!(result.details["output_truncated"], true);
}

#[test]
fn parse_target_spec() {
    assert_eq!(BashTargetSpec::parse(None), BashTarget::Local);
    assert_eq!(BashTargetSpec::parse(Some("")), BashTarget::Local);
    assert_eq!(BashTargetSpec::parse(Some("local")), BashTarget::Local);
    assert_eq!(BashTargetSpec::parse(Some("LocalHost")), BashTarget::Local);
    assert_eq!(BashTargetSpec::parse(Some(".")), BashTarget::Local);
    assert!(matches!(
        BashTargetSpec::parse(Some("node-1")),
        BashTarget::Unsupported(_)
    ));
}

#[test]
fn overlay_env_prepends_bin_dir() {
    let overlay = BinOverlayConfig::local("/tmp/llm_bash_overlay");
    let env = prepare_shell_env(
        &overlay,
        &[("PATH".to_string(), "/usr/bin:/bin".to_string())],
        false,
    );
    let path = env
        .iter()
        .find(|(k, _)| k == "PATH")
        .map(|(_, v)| v.as_str())
        .unwrap_or_default();
    assert!(
        path.starts_with("/tmp/llm_bash_overlay:"),
        "got PATH={path}"
    );

    let env_disabled = prepare_shell_env(
        &BinOverlayConfig::disabled(),
        &[("PATH".into(), "/p".into())],
        false,
    );
    let path2 = env_disabled
        .iter()
        .find(|(k, _)| k == "PATH")
        .map(|(_, v)| v.clone())
        .unwrap();
    assert_eq!(
        path2,
        "/p:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
    );
}

#[test]
fn overlay_env_stacks_multiple_layers_in_priority_order() {
    let overlay =
        BinOverlayConfig::layered(["/a/session", "/a/agent", "/a/runtime", "/a/system"]);
    let env = prepare_shell_env(
        &overlay,
        &[("PATH".to_string(), "/usr/bin:/bin".to_string())],
        false,
    );
    let path = env
        .iter()
        .find(|(k, _)| k == "PATH")
        .map(|(_, v)| v.clone())
        .unwrap();
    assert_eq!(
        path,
        "/a/session:/a/agent:/a/runtime:/a/system:/usr/bin:/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/sbin"
    );
}

#[test]
fn overlay_env_adds_system_bins_when_path_missing() {
    let env = prepare_shell_env(&BinOverlayConfig::disabled(), &[], cfg!(windows));
    let path = env
        .iter()
        .find(|(k, _)| k == "PATH")
        .map(|(_, v)| v.as_str())
        .unwrap_or_default();
    if cfg!(windows) {
        let root = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        assert!(
            path.split(';')
                .any(|entry| Path::new(entry) == root.join("System32")),
            "got PATH={path}"
        );
    } else {
        assert!(
            path.split(':').any(|entry| entry == "/usr/bin"),
            "got PATH={path}"
        );
    }
}

#[tokio::test]
async fn exec_dir_under_the_run_keeps_command_output_and_exit() {
    let (dir, workspace) = ws();
    let run_dir = dir.path().join("runs 中文 ' space").join("r1");
    let slot = new_run_binding_slot();
    *slot.lock().unwrap() = Some(RunBinding {
        run_id: "r1".into(),
        run_dir: Some(run_dir.clone()),
    });
    let runner = Arc::new(LocalProcessBashRunner::new().with_run_binding(slot));
    let tool = ShellTool::with_runner(LlmBashConfig::local_workspace(workspace), runner);
    let command = if cfg!(windows) {
        "[Console]::WriteLine('out'); [Console]::Error.WriteLine('err'); exit 3"
    } else {
        "echo out; echo err >&2; exit 3"
    };
    let result = crate::runtime::CURRENT_TOOL_CALL
        .scope(
            "call-7".into(),
            tool.call(&ctx(), json!({ "command": command })),
        )
        .await
        .unwrap();
    assert_eq!(result.details["exit_code"], 3);
    let exec = run_dir.join("exec").join("call-7");
    assert_eq!(fs::read_to_string(exec.join("exit")).unwrap().trim(), "3");
    assert_eq!(
        fs::read_to_string(exec.join("stdout"))
            .unwrap()
            .replace("\r\n", "\n"),
        "out\n"
    );
    assert_eq!(
        fs::read_to_string(exec.join("stderr"))
            .unwrap()
            .replace("\r\n", "\n"),
        "err\n"
    );
    assert_eq!(
        fs::read_to_string(exec.join("command")).unwrap().trim(),
        command
    );
    assert_eq!(read_exit_file(&exec), Some(3));
}
