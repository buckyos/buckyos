//! Using an online item that may not be on the node yet: whoever needs it first asks the node for it and waits. Only the
//! node's reconciler downloads (one download per item and tools root); a user only writes the request key
//! (`nodes/<node>/ext_tools_online/<item>`, through whatever path it has) and watches the record. One use asks at most
//! once: the download that answers its request, or the reconciler's answer that it will not try yet, is the outcome.

use super::*;
use async_trait::async_trait;
use futures_util::future::BoxFuture;

/// How often a waiting use looks at the record again.
pub const EXT_TOOLS_ONLINE_POLL: Duration = Duration::from_secs(2);
/// A request nothing picks up (the reconciler is not running) fails after this long.
pub const EXT_TOOLS_ONLINE_UNANSWERED: Duration = Duration::from_secs(300);

/// What one use of an online item does next, by its record and the request it made (`asked_ms`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnlineItemStep {
    Ready,
    /// Not there and this use has not asked: ask now.
    Ask,
    /// Being downloaded, or asked for and not answered yet.
    Waiting { downloaded_bytes: u64, size_bytes: u64 },
    /// The answer to this use's request was a failure, or nothing answered it.
    Failed(String),
}

/// `status` and `request_ms` are what the tools root says of the item (an [`ExtToolsOnlineEntry`], or a record read on
/// its own).
pub fn online_item_step(item: &str, status: &ExtToolsOnlineStatus, request_ms: u64, asked_ms: Option<u64>, now_ms: u64) -> OnlineItemStep {
    match status.state {
        ExtToolsOnlineState::Ready => OnlineItemStep::Ready,
        ExtToolsOnlineState::Downloading => OnlineItemStep::Waiting { downloaded_bytes: status.downloaded_bytes.min(status.size_bytes), size_bytes: status.size_bytes },
        ExtToolsOnlineState::Missing | ExtToolsOnlineState::Failed => match asked_ms {
            None => OnlineItemStep::Ask,
            Some(asked) if request_ms >= asked => OnlineItemStep::Failed(match (status.state, status.error.as_deref().map(str::trim).filter(|e| !e.is_empty())) {
                (ExtToolsOnlineState::Failed, Some(error)) => format!("downloading {item} failed: {error}"),
                (ExtToolsOnlineState::Failed, None) => format!("downloading {item} failed"),
                _ => format!("{item} is still missing after its download request was answered"),
            }),
            Some(asked) if now_ms > asked + EXT_TOOLS_ONLINE_UNANSWERED.as_millis() as u64 => {
                OnlineItemStep::Failed(format!("the node did not answer the download request of {item} in {}s", EXT_TOOLS_ONLINE_UNANSWERED.as_secs()))
            }
            Some(_) => OnlineItemStep::Waiting { downloaded_bytes: 0, size_bytes: status.size_bytes },
        },
    }
}

/// A node's online items as one user sees them.
#[async_trait]
pub trait OnlineItemNode: Send + Sync {
    /// The items the packages installed there declare, with their records.
    async fn online(&self) -> ExtToolsResult<BTreeMap<String, ExtToolsOnlineEntry>>;
    /// Ask the node's reconciler to download `item` of `package`; returns the request's `request_ms`.
    async fn request(&self, item: &str, package: &str) -> ExtToolsResult<u64>;
}

/// Hears `(downloaded_bytes, size_bytes)` of the items a use waits for, at every look.
pub type OnlineItemProgress<'a> = Option<&'a (dyn Fn(u64, u64) -> BoxFuture<'static, ()> + Send + Sync)>;

/// `items` in place on `node`. Asks for each one that is not there, at most once, and waits for all of them.
pub async fn ensure_online_items(node: &dyn OnlineItemNode, items: &[&str], progress: OnlineItemProgress<'_>) -> ExtToolsResult<()> {
    let mut asked: BTreeMap<String, u64> = BTreeMap::new();
    let mut fetching: Option<Vec<String>> = None;
    loop {
        let entries = node.online().await?;
        let mut waiting = false;
        for item in items {
            let entry = entries.get(*item).ok_or_else(|| format!("no package installed on this node declares the online item `{item}`"))?;
            match online_item_step(item, &entry.status, entry.request_ms, asked.get(*item).copied(), now_ms()) {
                OnlineItemStep::Ready => {}
                OnlineItemStep::Waiting { .. } => waiting = true,
                OnlineItemStep::Ask => {
                    asked.insert(item.to_string(), node.request(item, &entry.package).await?);
                    waiting = true;
                }
                OnlineItemStep::Failed(error) => return Err(error),
            }
        }
        if !waiting {
            return Ok(());
        }
        if let Some(progress) = progress {
            let fetching = fetching.get_or_insert_with(|| {
                items.iter().filter(|i| entries.get(**i).is_none_or(|e| e.status.state != ExtToolsOnlineState::Ready)).map(|i| i.to_string()).collect()
            });
            let (size, done) = fetching.iter().filter_map(|i| entries.get(i)).fold((0, 0), |(size, done), entry| {
                let got = match online_item_step(&entry.id, &entry.status, entry.request_ms, asked.get(&entry.id).copied(), now_ms()) {
                    OnlineItemStep::Waiting { downloaded_bytes, .. } => downloaded_bytes,
                    OnlineItemStep::Ready => entry.status.size_bytes,
                    _ => 0,
                };
                (size + entry.status.size_bytes, done + got)
            });
            progress(done, size).await;
        }
        tokio::time::sleep(EXT_TOOLS_ONLINE_POLL).await;
    }
}
