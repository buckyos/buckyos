//! The browser downloaded on its first use. Chrome for Testing is an online item of the extension package that brings
//! `chromium` (ext-core): the node's reconciler downloads it when asked. `browser.ensure` asks for it the first time a
//! use finds it missing and answers at once with how far the download is; the caller asks again with the `request_ms`
//! it was given until the browser is there or the answer to that request is a failure (Agent Browser Protocol §2).

use std::sync::Arc;

use async_trait::async_trait;
use buckyos_api::ext_tools_install::{online_item_step, OnlineItemStep};
use buckyos_api::ExtToolsOnlineState;
use serde_json::{json, Value};

use super::process::{Chromium, BROWSER_ITEM};
use super::{now_ms, BrowserError, BrowserModule};

/// How this service asks its node for an online item, and where it reads the progress its own record cannot show.
#[async_trait]
pub trait OnlineRequests: Send + Sync + std::fmt::Debug {
    /// Ask the node this service runs on to download `item` of `package`; returns the request's `request_ms`.
    async fn request(&self, package: &str, item: &str) -> Result<u64, String>;
    /// `(downloaded_bytes, size_bytes)` of a download the node reports, when its tools root is one this service sees
    /// only the end of (a volume of a container engine in a VM).
    async fn progress(&self, package: &str, item: &str) -> Option<(u64, u64)>;
}

/// The Zone this service runs in: control-panel's `ext_tools.download` for this node, and its `ext_tools.status`.
#[derive(Debug, Default)]
pub struct ZoneRequests;

fn this_node() -> Option<String> {
    let runtime = buckyos_api::get_buckyos_api_runtime().ok()?;
    runtime.device_config.as_ref().map(|d| d.name.clone())
}

#[async_trait]
impl OnlineRequests for ZoneRequests {
    async fn request(&self, package: &str, item: &str) -> Result<u64, String> {
        let runtime = buckyos_api::get_buckyos_api_runtime().map_err(|e| e.to_string())?;
        let client = runtime.get_zone_service_krpc_client("control-panel").await.map_err(|e| e.to_string())?;
        let answer = client
            .call("ext_tools.download", json!({ "id": package, "item": item, "node": this_node() }))
            .await
            .map_err(|e| e.to_string())?;
        answer["request_ms"].as_u64().ok_or_else(|| format!("control-panel answered without request_ms: {answer}"))
    }

    async fn progress(&self, package: &str, item: &str) -> Option<(u64, u64)> {
        let node = this_node()?;
        let runtime = buckyos_api::get_buckyos_api_runtime().ok()?;
        let client = runtime.get_zone_service_krpc_client("control-panel").await.ok()?;
        let status = client.call("ext_tools.status", json!({})).await.ok()?;
        progress_in(&status, package, item, &node)
    }
}

/// The progress `ext_tools.status` reports of `item` of `package` on `node`, while it is being downloaded. Pure.
pub fn progress_in(status: &Value, package: &str, item: &str, node: &str) -> Option<(u64, u64)> {
    let entry = status["packages"].as_array()?.iter().find(|p| p["id"] == package)?;
    let online = &entry["nodes"][node]["online"][item];
    (online["state"] == "downloading").then(|| (online["downloaded_bytes"].as_u64().unwrap_or(0), online["size_bytes"].as_u64().unwrap_or(0)))
}

impl BrowserModule {
    fn online_requests(&self) -> Arc<dyn OnlineRequests> {
        self.tuning.online_requests.clone().unwrap_or_else(|| Arc::new(ZoneRequests))
    }

    /// The download step of `browser.ensure`: `None` when the browser is on this node (or this agent has no browser
    /// for another reason, which starting it reports), else `download` of the answer. `asked_ms`: the request this use
    /// made at an earlier call. A use asks at most once; the answer to its request, when it is a failure, is the error.
    pub async fn download_step(&self, asked_ms: Option<u64>) -> Result<Option<Value>, BrowserError> {
        if !self.cfg.enabled {
            return Ok(None);
        }
        let Chromium::NotDownloaded { online, .. } = self.chromium() else {
            return Ok(None);
        };
        let status = online.status.clone().map_err(|why| BrowserError::no_browser("not_downloaded", why))?;
        let (downloaded_bytes, size_bytes, request_ms) = match online_item_step(BROWSER_ITEM, &status, online.request_ms, asked_ms, now_ms()) {
            OnlineItemStep::Ready => return Ok(None),
            OnlineItemStep::Failed(why) => return Err(BrowserError::no_browser("not_downloaded", format!("the browser is not on this node: {why}"))),
            OnlineItemStep::Ask => {
                let request_ms = self.online_requests().request(&online.package, BROWSER_ITEM).await.map_err(|e| {
                    BrowserError::no_browser("not_downloaded", format!("the browser is not on this node, and asking the node to download it failed: {e}"))
                })?;
                log::info!("browser: first use on this node: asked for the online item {BROWSER_ITEM} of {} (request {request_ms})", online.package);
                (0, status.size_bytes, Some(request_ms))
            }
            OnlineItemStep::Waiting { downloaded_bytes, size_bytes } => {
                let reported = match (downloaded_bytes, status.state) {
                    (0, ExtToolsOnlineState::Downloading) => self.online_requests().progress(&online.package, BROWSER_ITEM).await,
                    _ => None,
                };
                let (downloaded_bytes, size_bytes) = reported.unwrap_or((downloaded_bytes, size_bytes));
                (downloaded_bytes, size_bytes, asked_ms)
            }
        };
        Ok(Some(json!({
            "package": online.package,
            "item": BROWSER_ITEM,
            "state": "downloading",
            "downloaded_bytes": downloaded_bytes,
            "size_bytes": size_bytes,
            "request_ms": request_ms,
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nodes_report_gives_the_progress_of_a_download() {
        let status = json!({ "packages": [
            { "id": "ext-core", "nodes": { "ood1": { "online": { "chromium": { "state": "downloading", "downloaded_bytes": 5, "size_bytes": 10 } } } } },
        ]});
        assert_eq!(progress_in(&status, "ext-core", "chromium", "ood1"), Some((5, 10)));
        assert_eq!(progress_in(&status, "ext-core", "chromium", "ood2"), None);
        assert_eq!(progress_in(&status, "ext-fonts", "chromium", "ood1"), None);
    }
}
