//! Changed keys and quota warnings out to KEvent (design/nfs_server/nfs-bucket-design.md §4).
//! Keys are private: they only go to the authenticated bucket key plane, which asks
//! `bucket.check_key_events` before it lets a session follow them.

use super::{app_name, spec, RbacPolicy, Session};
use crate::state::SharedState;
use bucket_store::{Action, BucketError, BucketEvent, BucketResult, BucketScope, EventSink};
use buckyos_api::{get_buckyos_api_runtime, BucketKey, BucketKeyChange, BucketKeysPublish, KEVENT_BUCKET_KEYS_PUBLISH_PATH, MAX_BUCKET_KEYS};
use std::time::Duration;
use tokio::sync::mpsc;

/// Reminders may be lost; a KEvent service that is down does not pile them up.
const QUEUE: usize = 4096;

/// The user's own buckets of the app they are signed in to, `subscribe` and `read` on every key
/// by RBAC. Grants, capability tokens and share links do not count, Agents and services neither.
pub async fn check(state: &SharedState, session: &Session, keys: &[BucketKey]) -> BucketResult<bool> {
    if keys.is_empty() || keys.len() > MAX_BUCKET_KEYS {
        return Err(BucketError::InvalidArgument(format!("1 to {MAX_BUCKET_KEYS} keys")));
    }
    let Session::User { user, app_key, app, token, sudo, .. } = session else { return Ok(false) };
    let own = |k: &BucketKey| k.bucket_id.scope == BucketScope::User && k.bucket_id.owner == *user && k.bucket_id.appid == app_name(app_key);
    if !keys.iter().all(own) {
        return Ok(false);
    }
    let policy = RbacPolicy {
        state: state.clone(),
        user: user.clone(),
        app_key: app_key.clone(),
        app: app.clone(),
        token: token.clone(),
        sudo: *sudo,
        cache: Default::default(),
    };
    for BucketKey { bucket_id, key } in keys {
        bucket_store::validate_key(key)?;
        match spec::ensure(state, bucket_id).await {
            Ok(_) => {}
            Err(BucketError::BucketNotFound(_)) => return Ok(false),
            Err(e) => return Err(e),
        }
        let resource = bucket_id.resource(key);
        if !policy.enforce(&resource, "subscribe").await || !policy.enforce(&resource, Action::Read.as_str()).await {
            return Ok(false);
        }
    }
    Ok(true)
}

pub struct KEventSink {
    keys: mpsc::Sender<BucketKeyChange>,
}

impl KEventSink {
    pub fn start() -> Self {
        let (keys, changes) = mpsc::channel(QUEUE);
        tokio::spawn(report(changes));
        KEventSink { keys }
    }
}

impl EventSink for KEventSink {
    fn emit(&self, event: BucketEvent) {
        let id = match &event {
            BucketEvent::KeyChanged { bucket_id, key, change } => {
                if bucket_id.scope == BucketScope::User {
                    let _ = self.keys.try_send(BucketKeyChange { key: BucketKey { bucket_id: bucket_id.clone(), key: key.clone() }, change: *change });
                }
                return;
            }
            BucketEvent::QuotaWarning { bucket_id: Some(b), .. } => buckyos_api::bucket_quota_event_id(b),
            BucketEvent::QuotaWarning { pool_kind, pool_id, .. } => {
                let pool = pool_id.clone().unwrap_or_default().replace('@', "/");
                format!("/bucket-quota/{}/{}", pool_kind.map(|k| k.as_str()).unwrap_or("pool"), pool)
            }
        };
        let Ok(data) = serde_json::to_value(&event) else { return };
        tokio::spawn(async move {
            let Ok(runtime) = get_buckyos_api_runtime() else { return };
            match runtime.get_kevent_client().await {
                Ok(client) => {
                    if let Err(e) = client.pub_event(&id, data).await {
                        log::debug!("bucket event {id}: {e:?}");
                    }
                }
                Err(e) => log::debug!("bucket event {id}: no kevent client: {e:?}"),
            }
        });
    }
}

async fn report(mut changes: mpsc::Receiver<BucketKeyChange>) {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(5)).no_proxy().build().unwrap_or_default();
    let mut batch = Vec::new();
    while changes.recv_many(&mut batch, MAX_BUCKET_KEYS).await > 0 {
        let body = BucketKeysPublish { changes: std::mem::take(&mut batch) };
        let Ok(runtime) = get_buckyos_api_runtime() else { continue };
        let sent = client
            .post(runtime.local_kevent_url(KEVENT_BUCKET_KEYS_PUBLISH_PATH))
            .bearer_auth(runtime.get_session_token().await)
            .json(&body)
            .send()
            .await
            .and_then(|r| r.error_for_status());
        if let Err(e) = sent {
            log::warn!("{} bucket key reminders were not delivered: {e}", body.changes.len());
        }
    }
}
