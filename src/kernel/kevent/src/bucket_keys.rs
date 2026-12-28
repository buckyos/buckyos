//! Changed bucket keys for the sessions that may read them (`design/nfs_server/nfs-bucket-design.md` §4).
//!
//! Key names are private, so this plane shares nothing with the open topics: nfs-server reports
//! over an authenticated request, a subscriber names exact keys, and both the login and the
//! access are checked before a stream starts, before it delivers and while it is idle.

use async_trait::async_trait;
use buckyos_api::bucket_client::{BucketKey, BucketKeyChange, KeyChange};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::{timeout, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// No valid login behind the token.
    Unauthenticated,
    Forbidden,
    /// Nobody could be asked; nothing is delivered until somebody answers.
    Unavailable(String),
}

#[async_trait]
pub trait BucketKeyGate: Send + Sync {
    /// The expiry (unix seconds) of a session that may read and follow every one of `keys` now.
    async fn check_subscriber(&self, token: &str, keys: &[BucketKey]) -> Result<u64, Refusal>;
    /// Whether the token is nfs-server's own.
    async fn check_publisher(&self, token: &str) -> Result<(), Refusal>;
}

#[derive(Debug, Clone, Copy)]
pub struct BucketKeyTiming {
    /// An idle stream is checked this often. With `check_timeout` it bounds how long a stream
    /// outlives a logout or a withdrawn right (60 seconds at most).
    pub recheck: Duration,
    /// A check this recent covers a delivery.
    pub fresh: Duration,
    pub retry: Duration,
    pub check_timeout: Duration,
}

impl Default for BucketKeyTiming {
    fn default() -> Self {
        Self {
            recheck: Duration::from_secs(20),
            fresh: Duration::from_secs(5),
            retry: Duration::from_secs(5),
            check_timeout: Duration::from_secs(10),
        }
    }
}

struct Subscription {
    keys: Vec<BucketKey>,
    index: HashSet<BucketKey>,
    pending: Mutex<HashMap<BucketKey, KeyChange>>,
    notify: Notify,
}

#[derive(Default)]
struct Registry {
    subscriptions: Mutex<HashMap<u64, Arc<Subscription>>>,
    seq: AtomicU64,
}

#[derive(Clone)]
pub struct BucketKeyHub {
    registry: Arc<Registry>,
    gate: Arc<dyn BucketKeyGate>,
    timing: BucketKeyTiming,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamStep {
    Changes(Vec<BucketKeyChange>),
    Idle,
    /// The stream is over; nothing pending is delivered any more.
    Ended(&'static str),
}

pub struct BucketKeyStream {
    hub: BucketKeyHub,
    id: u64,
    subscription: Arc<Subscription>,
    token: String,
    expires_at: u64,
    checked_at: Instant,
    next_check: Instant,
}

impl BucketKeyHub {
    pub fn new(gate: Arc<dyn BucketKeyGate>) -> Self {
        Self::with_timing(gate, BucketKeyTiming::default())
    }

    pub fn with_timing(gate: Arc<dyn BucketKeyGate>, timing: BucketKeyTiming) -> Self {
        Self {
            registry: Default::default(),
            gate,
            timing,
        }
    }

    pub async fn publish(&self, token: &str, changes: Vec<BucketKeyChange>) -> Result<(), Refusal> {
        self.gate.check_publisher(token).await?;
        let subscriptions: Vec<_> = self
            .registry
            .subscriptions
            .lock()
            .unwrap()
            .values()
            .cloned()
            .collect();
        for BucketKeyChange { key, change } in changes {
            for s in subscriptions.iter().filter(|s| s.index.contains(&key)) {
                s.pending.lock().unwrap().insert(key.clone(), change);
                s.notify.notify_one();
            }
        }
        Ok(())
    }

    pub async fn subscribe(
        &self,
        token: &str,
        keys: Vec<BucketKey>,
    ) -> Result<BucketKeyStream, Refusal> {
        let expires_at = self.check(token, &keys).await?;
        let subscription = Arc::new(Subscription {
            index: keys.iter().cloned().collect(),
            keys,
            pending: Default::default(),
            notify: Notify::new(),
        });
        let id = self.registry.seq.fetch_add(1, Ordering::Relaxed) + 1;
        self.registry
            .subscriptions
            .lock()
            .unwrap()
            .insert(id, subscription.clone());
        let now = Instant::now();
        Ok(BucketKeyStream {
            hub: self.clone(),
            id,
            subscription,
            token: token.to_string(),
            expires_at,
            checked_at: now,
            next_check: now + self.timing.recheck,
        })
    }

    pub fn subscription_count(&self) -> usize {
        self.registry.subscriptions.lock().unwrap().len()
    }

    async fn check(&self, token: &str, keys: &[BucketKey]) -> Result<u64, Refusal> {
        timeout(
            self.timing.check_timeout,
            self.gate.check_subscriber(token, keys),
        )
        .await
        .unwrap_or_else(|_| Err(Refusal::Unavailable("the check timed out".to_string())))
    }
}

impl BucketKeyStream {
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Waits up to `max_wait` for something to tell the subscriber.
    pub async fn next(&mut self, max_wait: Duration) -> StreamStep {
        let deadline = Instant::now() + max_wait;
        loop {
            let left = self.expires_at.saturating_sub(unix_now());
            if left == 0 {
                return StreamStep::Ended("session_expired");
            }
            let now = Instant::now();
            let pending = !self.subscription.pending.lock().unwrap().is_empty();
            let fresh = now < self.checked_at + self.hub.timing.fresh;
            if pending && fresh {
                let changes = std::mem::take(&mut *self.subscription.pending.lock().unwrap());
                return StreamStep::Changes(
                    changes
                        .into_iter()
                        .map(|(key, change)| BucketKeyChange { key, change })
                        .collect(),
                );
            }
            // While nobody answers, a waiting change does not make the checks more frequent.
            let answered = self.next_check == self.checked_at + self.hub.timing.recheck;
            if now >= self.next_check || (pending && answered) {
                match self.hub.check(&self.token, &self.subscription.keys).await {
                    Ok(expires_at) => {
                        self.expires_at = expires_at;
                        self.checked_at = Instant::now();
                        self.next_check = self.checked_at + self.hub.timing.recheck;
                    }
                    Err(Refusal::Unauthenticated) => return StreamStep::Ended("session_ended"),
                    Err(Refusal::Forbidden) => return StreamStep::Ended("access_denied"),
                    Err(Refusal::Unavailable(reason)) => {
                        log::debug!("bucket key stream {} is paused: {reason}", self.id);
                        self.next_check = Instant::now() + self.hub.timing.retry;
                    }
                }
                continue;
            }
            if now >= deadline {
                return StreamStep::Idle;
            }
            let wake = deadline
                .min(self.next_check)
                .min(now + Duration::from_secs(left));
            let _ = timeout(wake - now, self.subscription.notify.notified()).await;
        }
    }
}

impl Drop for BucketKeyStream {
    fn drop(&mut self) {
        self.hub
            .registry
            .subscriptions
            .lock()
            .unwrap()
            .remove(&self.id);
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
