use async_trait::async_trait;

use crate::item::{FeedItem, ItemHeader};
use crate::merge::MergedSet;

/// What the using service knows about its own items. The crate never
/// interprets `content`.
#[async_trait]
pub trait FeedConsumer: Send + Sync {
    /// Whether this binary understands the item (normally its `schema_version`).
    fn supports(&self, header: &ItemHeader) -> bool;
    fn validate_item(&self, item: &FeedItem) -> Result<(), String>;
    /// Checks a whole candidate set before it becomes effective.
    async fn validate_merged(&self, merged: &MergedSet) -> Result<(), String>;
}

/// An unsigned local override (for AICC: the local directory at 900 and
/// system-config at 1000). Always above remote and preinstalled items.
#[async_trait]
pub trait LocalLayer: Send + Sync {
    fn layer_id(&self) -> &str;
    fn trust_level(&self) -> i32;
    /// Returns a revision string that changes whenever the items change.
    async fn load(&self) -> Result<(String, Vec<FeedItem>), String>;
}
