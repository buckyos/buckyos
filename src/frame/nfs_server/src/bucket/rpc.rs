//! kRPC `bucket.*` at `/kapi/nfs-server` (design §12.1). Callers authenticate
//! with the kRPC session token; a `bkt_` capability token may ride in
//! `params.access_token`.

use super::{caller_of, is_admin, session_of, spec, user_of, Session};
use crate::state::SharedState;
use axum::body::Bytes;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::Json;
use bucket_store::*;
use buckyos_api::bucket_client::{AppRelease, BucketCapabilities, ReleaseAction, ReleasedBucket};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const KRPC_PATH: &str = "/kapi/nfs-server";
/// Browser runtimes address services as `/kapi/<service>/`.
pub const KRPC_PATH_SLASH: &str = "/kapi/nfs-server/";

fn arg<T: DeserializeOwned>(p: &Value, key: &str) -> BucketResult<T> {
    serde_json::from_value(p.get(key).cloned().unwrap_or(Value::Null)).map_err(|e| BucketError::InvalidArgument(format!("{key}: {e}")))
}

fn opt<T: DeserializeOwned>(p: &Value, key: &str) -> BucketResult<Option<T>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|e| BucketError::InvalidArgument(format!("{key}: {e}"))),
    }
}

fn whole<T: DeserializeOwned>(p: &Value) -> BucketResult<T> {
    serde_json::from_value(p.clone()).map_err(|e| BucketError::InvalidArgument(e.to_string()))
}

fn to_value<T: serde::Serialize>(v: T) -> BucketResult<Value> {
    serde_json::to_value(v).map_err(BucketError::from)
}

fn rpc_error(seq: u64, e: &BucketError) -> Response {
    let mut body = json!({"error": format!("{}: {}", e.code(), e), "code": e.code(), "sys": [seq]});
    if let Some(data) = e.data() {
        body["data"] = data;
    }
    Json(body).into_response()
}

pub async fn krpc(State(state): State<SharedState>, body: Bytes) -> Response {
    let req: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => return rpc_error(0, &BucketError::InvalidArgument(format!("invalid request: {e}"))),
    };
    let seq = req["sys"][0].as_u64().unwrap_or(0);
    let Some(method) = req["method"].as_str() else { return rpc_error(seq, &BucketError::InvalidArgument("method required".into())) };
    let params = req.get("params").cloned().unwrap_or(Value::Null);
    let token = req["sys"][1].as_str().filter(|t| !t.trim().is_empty());
    let session = match session_of(&state, token).await {
        Ok(s) => s,
        Err(e) => return rpc_error(seq, &e),
    };
    match dispatch(&state, &session, method, &params).await {
        Ok(v) => Json(json!({"result": v, "sys": [seq]})).into_response(),
        Err(e) => {
            if !matches!(e, BucketError::NoSuchKey(_) | BucketError::PreconditionFailed(_)) {
                log::info!("bucket rpc {method} failed: {e}");
            }
            rpc_error(seq, &e)
        }
    }
}

async fn bucket_arg(state: &SharedState, p: &Value) -> BucketResult<BucketId> {
    let id: BucketId = arg::<String>(p, "bucket_id")?.parse()?;
    spec::ensure(state, &id).await?;
    Ok(id)
}

/// S3 keys are managed by the user from their own UI, for themselves (§12.3).
fn own_user(session: &Session) -> BucketResult<String> {
    match session {
        Session::Open => Ok("local".into()),
        Session::User { user, app_key, app_session: false, .. } if app_key.starts_with("system:") => Ok(user.clone()),
        _ => Err(BucketError::PermissionDenied("S3 access keys are managed from the user's own session".into())),
    }
}

fn require_admin(admin: bool) -> BucketResult<()> {
    if admin {
        Ok(())
    } else {
        Err(BucketError::PermissionDenied("admin only".into()))
    }
}

/// An app instance was uninstalled (§4.5.1): documents and collected buckets stay as
/// orphans for the user, app_data stays only when the user kept the app's data, the
/// rest are deleted. The caller has already withdrawn the declarations, so the spec
/// sync that follows does not bring them back.
async fn release_app(state: &SharedState, store: &BucketStore, appid: &str, owner: &str, keep_app_data: bool) -> BucketResult<AppRelease> {
    state.end_app_grants(&format!("{appid}@{owner}")).map_err(|e| BucketError::Internal(e.message))?;
    let mut buckets = Vec::new();
    for b in store.list_buckets(Some(owner), Some(appid), None)? {
        let keep = b.data_policy.user_owned() || (keep_app_data && b.data_policy == DataPolicy::AppData);
        let action = if keep {
            store.mark_orphaned(&b.bucket_id)?;
            ReleaseAction::Orphaned
        } else {
            store.delete_bucket(&b.bucket_id, &Caller::system()).await?;
            ReleaseAction::Deleted
        };
        log::info!("released bucket {} ({}) of {appid}@{owner}: {action:?}", b.bucket_id, b.data_policy);
        buckets.push(ReleasedBucket { bucket_id: b.bucket_id, data_policy: b.data_policy, unique_bytes: b.unique_bytes, action });
    }
    state.buckets.synced.lock().unwrap().insert(format!("{appid}@{owner}"), std::time::Instant::now());
    Ok(AppRelease { appid: appid.to_string(), owner: owner.to_string(), buckets })
}

pub async fn dispatch(state: &SharedState, session: &Session, method: &str, p: &Value) -> BucketResult<Value> {
    if method.starts_with("share.shelf.") {
        if !matches!(session, Session::Service { service, .. } if service == buckyos_api::CONTROL_PANEL_SERVICE_NAME) {
            return Err(BucketError::PermissionDenied("shelf links require the control-panel service".into()));
        }
        return crate::share::rpc::shelf::dispatch(state, method, p).await;
    }
    let store = state.buckets.store(state).await?.clone();
    let caller = caller_of(state, session, opt::<String>(p, "access_token")?).await;
    let c = &caller;
    match method {
        "bucket.list" => {
            if let Some(user) = user_of(session) {
                spec::sync_user(state, user).await?;
            }
            spec::sync_zone(state).await?;
            let scope: Option<BucketScope> = opt(p, "scope")?;
            let appid: Option<String> = opt(p, "appid")?;
            let mut out = Vec::new();
            for b in store.list_buckets(None, appid.as_deref(), scope)? {
                if store.check_access(&b.bucket_id, c, Action::List, None, None).await?.allowed {
                    out.push(b);
                }
            }
            to_value(out)
        }
        "bucket.stat" => {
            let id = bucket_arg(state, p).await?;
            let info = store.stat(&id, c).await?;
            let mut v = to_value(&info)?;
            v["issues"] = json!(store.issues(&id)?);
            Ok(v)
        }
        "bucket.delete_bucket" => {
            let id = bucket_arg(state, p).await?;
            store.delete_bucket(&id, c).await?;
            Ok(json!({"deleted": true}))
        }
        "bucket.set_versioning" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.set_versioning(&id, c, arg(p, "enabled")?).await?)
        }
        "bucket.put" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.put(&id, c, whole(p)?).await?)
        }
        "bucket.get" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.get(&id, c, &arg::<String>(p, "key")?, opt(p, "version")?).await?)
        }
        "bucket.head" => {
            let id = bucket_arg(state, p).await?;
            let (binding, availability) = store.head(&id, c, &arg::<String>(p, "key")?, opt(p, "version")?).await?;
            let availability = crate::ndn::ambient::availability(state, availability, &binding);
            Ok(json!({"binding": binding, "availability": availability}))
        }
        "bucket.delete" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.delete(&id, c, &arg::<String>(p, "key")?, opt(p, "version")?, opt(p, "if_match")?).await?)
        }
        "bucket.list_objects" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.list_objects(&id, c, &whole(p)?).await?)
        }
        "bucket.list_versions" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.list_versions(&id, c, &arg::<String>(p, "key")?).await?)
        }
        "bucket.copy" => {
            let req: CopyRequest = whole(p)?;
            spec::ensure(state, &req.src_bucket_id.parse()?).await?;
            spec::ensure(state, &req.dst_bucket_id.parse()?).await?;
            to_value(store.copy(c, req).await?)
        }
        "bucket.batch" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.batch(&id, c, arg(p, "ops")?).await?)
        }
        "bucket.capabilities" => to_value(BucketCapabilities::CURRENT),
        "bucket.check_key_events" => to_value(super::key_events::check(state, session, &arg::<Vec<buckyos_api::BucketKey>>(p, "keys")?).await?),
        "bucket.key_state" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.key_state(&id, c, &arg::<String>(p, "key")?).await?)
        }
        "bucket.commit" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.commit(&id, c, arg(p, "ops")?).await?)
        }
        "bucket.set_metadata" => {
            let id = bucket_arg(state, p).await?;
            let metadata: Option<BTreeMap<String, String>> = opt(p, "metadata")?;
            let tags: Option<BTreeMap<String, String>> = opt(p, "tags")?;
            to_value(store.set_metadata(&id, c, &arg::<String>(p, "key")?, opt(p, "content_type")?, metadata, tags).await?)
        }
        "bucket.grant" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.grant(&id, c, whole(p)?).await?)
        }
        "bucket.revoke" => {
            store.revoke(c, &arg::<String>(p, "grant_id")?).await?;
            Ok(json!({"revoked": true}))
        }
        "bucket.list_grants" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.list_grants(&id, c).await?)
        }
        "bucket.create_access_token" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.create_access_token(&id, c, whole(p)?).await?)
        }
        "bucket.revoke_access_token" => {
            store.revoke_access_token(c, &arg::<String>(p, "token_id")?).await?;
            Ok(json!({"revoked": true}))
        }
        "bucket.list_access_tokens" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.list_access_tokens(&id, c).await?)
        }
        "bucket.check_access" => {
            let id = bucket_arg(state, p).await?;
            let key: Option<String> = opt(p, "key")?;
            let prefix: Option<String> = opt(p, "prefix")?;
            to_value(store.check_access(&id, c, arg(p, "action")?, key.as_deref(), prefix.as_deref()).await?)
        }
        "bucket.get_quota" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.get_quota(&id, c).await?)
        }
        "bucket.set_quota" => {
            let id = bucket_arg(state, p).await?;
            let admin = is_admin(state, session).await;
            to_value(store.set_quota(&id, c, whole(p)?, admin).await?)
        }
        "bucket.clear_quota" => {
            require_admin(is_admin(state, session).await)?;
            let id = bucket_arg(state, p).await?;
            store.clear_quota(&id)?;
            to_value(store.get_quota(&id, &Caller::system()).await?)
        }
        "bucket.get_pool_quota" => {
            let kind: PoolKind = arg(p, "kind")?;
            let id: String = arg(p, "id")?;
            let own = match (kind, user_of(session)) {
                (PoolKind::User, Some(u)) => id == u,
                (PoolKind::App, Some(u)) => id.rsplit_once('@').is_some_and(|(_, owner)| owner == u),
                _ => false,
            };
            if !own {
                require_admin(is_admin(state, session).await)?;
            }
            to_value(store.get_pool_quota(kind, &id)?)
        }
        "bucket.set_pool_quota" => {
            require_admin(is_admin(state, session).await)?;
            let kind: PoolKind = arg(p, "kind")?;
            to_value(store.set_pool_quota(kind, &arg::<String>(p, "id")?, opt(p, "max_bytes")?, &c.principal())?)
        }
        "bucket.usage_report" => {
            let scope: ReportScope = arg(p, "kind")?;
            let id: Option<String> = opt(p, "id")?;
            let days: u32 = opt(p, "days")?.unwrap_or(30);
            let own = scope == ReportScope::User && id.as_deref().is_some_and(|i| Some(i) == user_of(session));
            if !own {
                require_admin(is_admin(state, session).await)?;
            }
            to_value(store.usage_report(scope, id.as_deref(), days)?)
        }
        "bucket.recompute_usage" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.recompute_usage_checked(&id, c).await?)
        }
        "bucket.collect_garbage" => {
            require_admin(is_admin(state, session).await)?;
            let report = super::tasks::collect_garbage(store.ndm(), super::tasks::MANUAL_GC_BUDGET).await.map_err(|e| BucketError::Store(e.to_string()))?;
            state.buckets.gc_log.lock().unwrap().manual(&report);
            to_value(report)
        }
        "bucket.gc_status" => {
            require_admin(is_admin(state, session).await)?;
            let log = state.buckets.gc_log.lock().unwrap().clone();
            let mut status = to_value(log)?;
            status["evict_enabled"] = json!(state.config.gc_evict);
            Ok(status)
        }
        "bucket.get_lifecycle" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.get_lifecycle(&id, c).await?)
        }
        "bucket.set_lifecycle" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.set_lifecycle(&id, c, arg(p, "rules")?).await?)
        }
        "bucket.snapshot" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.snapshot(&id, c, opt(p, "label")?, opt(p, "include_noncurrent")?.unwrap_or(false)).await?)
        }
        "bucket.list_snapshots" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.list_snapshots(&id, c).await?)
        }
        "bucket.delete_snapshot" => {
            let id = bucket_arg(state, p).await?;
            store.delete_snapshot(&id, c, &arg::<String>(p, "snapshot_id")?).await?;
            Ok(json!({"deleted": true}))
        }
        "bucket.restore_from_snapshot" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.restore_from_snapshot(&id, c, &arg::<String>(p, "root_obj_id")?).await?)
        }
        "bucket.export" => {
            let id = bucket_arg(state, p).await?;
            super::http::export(state, session, &store, &id, c, &arg::<String>(p, "snapshot_id")?, &arg::<String>(p, "target")?).await
        }
        "bucket.verify_references" => {
            let id = bucket_arg(state, p).await?;
            to_value(store.verify_references(&id, c, arg(p, "refs")?).await?)
        }
        "bucket.create_s3_key" => {
            let user = own_user(session)?;
            let scope: Option<S3KeyScope> = opt(p, "scope")?;
            to_value(store.create_s3_key(&user, &arg::<String>(p, "appid")?, scope, opt(p, "expires_at")?)?)
        }
        "bucket.list_s3_keys" => to_value(store.list_s3_keys(&own_user(session)?)?),
        "bucket.revoke_s3_key" => {
            store.revoke_s3_key(&own_user(session)?, &arg::<String>(p, "access_key_id")?)?;
            Ok(json!({"revoked": true}))
        }
        "bucket.release_app" => {
            let control_panel = matches!(session, Session::Service { service, .. } if service == buckyos_api::CONTROL_PANEL_SERVICE_NAME);
            if !control_panel {
                require_admin(is_admin(state, session).await)?;
            }
            let appid: String = arg(p, "appid")?;
            let owner: String = arg(p, "owner")?;
            to_value(release_app(state, &store, &appid, &owner, opt(p, "keep_app_data")?.unwrap_or(false)).await?)
        }
        "bucket.provide_public" => {
            crate::ndn::public::provide(state, session, &arg::<String>(p, "entry")?, &arg::<String>(p, "root_obj_id")?, &arg::<String>(p, "requested_by")?).await
        }
        "bucket.withdraw_public" => {
            let root: Option<String> = opt(p, "root_obj_id")?;
            crate::ndn::public::withdraw(state, session, &arg::<String>(p, "entry")?, root.as_deref()).await
        }
        "bucket.list_public" => crate::ndn::public::list(state, session).await,
        "bucket.cache_public" => crate::ndn::public::cache(state, session, &arg::<String>(p, "root_obj_id")?, &arg::<String>(p, "source")?).await,
        "bucket.grant_holdings" => {
            crate::ndm::grant_holdings(state, session, &arg::<String>(p, "user_id")?, &arg::<String>(p, "app_id")?, &arg::<Vec<String>>(p, "obj_ids")?, opt::<String>(p, "tag")?.as_deref()).await
        }
        "bucket.revoke_holdings" => {
            crate::ndm::revoke_holdings(state, session, &arg::<String>(p, "user_id")?, &arg::<String>(p, "app_id")?, &arg::<Vec<String>>(p, "obj_ids")?, &arg::<String>(p, "tag")?).await
        }
        "bucket.prefetch" => {
            let id = bucket_arg(state, p).await?;
            crate::ndn::ambient::prefetch(state, &store, &id, c, opt::<String>(p, "prefix")?.unwrap_or_default()).await
        }
        other => Err(BucketError::InvalidArgument(format!("unknown method {other}"))),
    }
}
