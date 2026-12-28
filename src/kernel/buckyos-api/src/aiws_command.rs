use serde_json::{json, Value};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

pub fn installation_root() -> std::path::PathBuf {
    buckyos_kit::get_buckyos_root_dir()
}

pub async fn invoke(request: Value) -> Result<Value, Value> {
    let failed = || json!({"code":"COMMAND_UNAVAILABLE","message":"the installed BuckyOS command provider did not answer"});
    let base = installation_root().join("libexec/buckyos-tool");
    let mut cmd = Command::new(base.join("runtime").join(if cfg!(windows) { "deno.exe" } else { "deno" }));
    cmd.current_dir(&base).env_clear().env("DENO_NO_UPDATE_CHECK", "1").args([
        "run",
        "--quiet",
        "--no-prompt",
        "--cached-only",
        "--no-lock",
        "--no-npm",
        "--no-remote",
        "--config",
        "cli/deno.json",
    ]);
    if let Some(root) = std::env::var_os("SYSTEMROOT") {
        cmd.env("SYSTEMROOT", root);
    }
    if request["op"] == "execute" {
        let endpoint = url::Url::parse(request["endpoint"].as_str().ok_or_else(failed)?).map_err(|_| failed())?;
        if !matches!(endpoint.scheme(), "http" | "https") || !endpoint.has_host() || !endpoint.username().is_empty() || endpoint.password().is_some() {
            return Err(failed());
        }
        let authority = &endpoint[url::Position::BeforeHost..url::Position::AfterPort];
        cmd.arg(format!("--allow-net={authority}"));
    }
    let mut child = cmd
        .arg("cli/runtime/aiws_command.ts")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| failed())?;
    let mut stdin = child.stdin.take().ok_or_else(failed)?;
    let mut stdout = child.stdout.take().ok_or_else(failed)?.take(8 * 1024 * 1024 + 1);
    let output = tokio::time::timeout(Duration::from_secs(30), async move {
        stdin.write_all(request.to_string().as_bytes()).await.map_err(|_| failed())?;
        drop(stdin);
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).await.map_err(|_| failed())?;
        if bytes.len() > 8 * 1024 * 1024 || !child.wait().await.map_err(|_| failed())?.success() {
            return Err(failed());
        }
        serde_json::from_slice::<Value>(&bytes).map_err(|_| failed())
    })
    .await
    .map_err(|_| failed())??;
    match output["ok"].as_bool() {
        Some(true) => Ok(output["result"].clone()),
        Some(false) if output["error"]["code"].is_string() => Err(output["error"].clone()),
        _ => Err(failed()),
    }
}
