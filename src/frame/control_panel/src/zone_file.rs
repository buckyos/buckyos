//! Reading a file of the Zone on behalf of a caller (I7): nfs-server resolves the path and checks the caller's
//! access with the caller's own token (NFSP `hello`, `stat`, `GET /nfs/v1/read/{node_id}`), so Control Panel never
//! reads more than the caller could.

use buckyos_api::{get_buckyos_api_runtime, NFS_SERVER_SERVICE_NAME};
use kRPC::RPCErrors;
use serde_json::{json, Value};
use std::path::Path;
use tokio::io::AsyncWriteExt;

fn error(message: impl Into<String>) -> RPCErrors {
    RPCErrors::ReasonError(message.into())
}

async fn control(
    client: &reqwest::Client,
    base: &reqwest::Url,
    token: &str,
    method: &str,
    body: Value,
) -> Result<Value, RPCErrors> {
    let mut url = base.clone();
    url.set_path(&format!("/nfs/v1/{method}"));
    let response = client
        .post(url)
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .map_err(|e| error(format!("ZONE_FILE_UNAVAILABLE: nfs-server {method} failed: {e}")))?;
    let parsed: Value = response
        .json()
        .await
        .map_err(|e| error(format!("ZONE_FILE_UNAVAILABLE: nfs-server {method} answered no JSON: {e}")))?;
    if parsed["ok"] != json!(true) {
        let code = parsed["error"]["code"].as_str().unwrap_or("INTERNAL");
        let message = parsed["error"]["message"].as_str().unwrap_or("");
        return Err(match code {
            "PERMISSION_DENIED" | "ACCESS_DENIED" => {
                RPCErrors::NoPermission(format!("ZONE_FILE_DENIED: {message}"))
            }
            "NOT_FOUND" => error(format!("ZONE_FILE_NOT_FOUND: {message}")),
            _ => error(format!("ZONE_FILE_UNAVAILABLE: {code}: {message}")),
        });
    }
    Ok(parsed["result"].clone())
}

/// Downloads `zone_path` (a dfs path such as `/home/alice/Downloads/x.pikg`) into `dest`, refusing anything that
/// is not a regular file or is larger than `max_bytes`. Returns the size written.
pub(crate) async fn download_zone_file(
    zone_path: &str,
    token: &str,
    dest: &Path,
    max_bytes: u64,
) -> Result<u64, RPCErrors> {
    if !zone_path.starts_with('/') || zone_path.split('/').any(|part| part == "..") {
        return Err(RPCErrors::ParseRequestError(
            "zone_path must be an absolute Zone path".to_string(),
        ));
    }
    let endpoint = get_buckyos_api_runtime()?
        .get_zone_service_url(NFS_SERVER_SERVICE_NAME, false)
        .await?;
    let base = reqwest::Url::parse(&endpoint)
        .map_err(|_| error("ZONE_FILE_UNAVAILABLE: invalid nfs-server endpoint"))?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| error(format!("ZONE_FILE_UNAVAILABLE: {e}")))?;
    let hello = control(&client, &base, token, "hello", json!({ "args": { "versions": ["nfsp/0"] } })).await?;
    let session = hello["session"]
        .as_str()
        .ok_or_else(|| error("ZONE_FILE_UNAVAILABLE: nfs-server opened no session"))?
        .to_string();
    let result = async {
        let info = control(
            &client,
            &base,
            token,
            "stat",
            json!({ "session": session, "at": { "path": zone_path }, "want": ["base", "ident"], "args": {} }),
        )
        .await?;
        if info["kind"].as_str() != Some("file") {
            return Err(error(format!("ZONE_FILE_NOT_A_FILE: `{zone_path}` is not a file")));
        }
        if info["size"].as_u64().is_some_and(|size| size > max_bytes) {
            return Err(error("pikg size exceeds staging quota"));
        }
        let node_id = info["node_id"]
            .as_str()
            .or_else(|| info["ref"]["node_id"].as_str())
            .ok_or_else(|| error("ZONE_FILE_UNAVAILABLE: nfs-server returned no node id"))?
            .to_string();
        let mut url = base.clone();
        url.set_path(&format!("/nfs/v1/read/{node_id}"));
        let mut response = client
            .get(url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| error(format!("ZONE_FILE_UNAVAILABLE: read failed: {e}")))?;
        if !response.status().is_success() {
            return Err(error(format!(
                "ZONE_FILE_UNAVAILABLE: read answered HTTP {}",
                response.status()
            )));
        }
        let mut file = tokio::fs::File::create(dest)
            .await
            .map_err(|e| error(format!("create work file failed: {e}")))?;
        let mut written: u64 = 0;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| error(format!("ZONE_FILE_UNAVAILABLE: read interrupted: {e}")))?
        {
            written += chunk.len() as u64;
            if written > max_bytes {
                return Err(error("pikg size exceeds staging quota"));
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| error(format!("write work file failed: {e}")))?;
        }
        file.flush()
            .await
            .map_err(|e| error(format!("write work file failed: {e}")))?;
        Ok(written)
    }
    .await;
    let _ = control(&client, &base, token, "bye", json!({ "session": session, "args": {} })).await;
    result
}
