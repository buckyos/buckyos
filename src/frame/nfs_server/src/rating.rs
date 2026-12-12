//! NFSP `rating.set` / `rating.get`: one 0–5 rating per rater on a file's
//! content, kept in `meta_records` (ns `rating`, key = the rater).
//!
//! - Anchor: the content ID, the `content` of a cyfile (not the cyfile ID,
//!   which includes the name). A local file up to 32 MiB gets the same
//!   `mix256:` chunk ID from its size and whole-file SHA-256 (the anchor's
//!   `full_hash` while its size and mtime still match, otherwise hashed once
//!   and cached like a preview input); a larger one stays on
//!   `obj:sha256:<hash>` until local files have object IDs.
//! - `rating.set { at | args.obj, args.value: 0–5 | null, args.rater? }`:
//!   a user writes only their own (`rater` is themselves); a service writes
//!   for the `rater` it must name. Without auth the one local user is `local`.
//! - `rating.get { args.objs?, args.ats? }`: per item in that order (`objs`
//!   first), `{anchor, ratings: {rater: value}, mine}` or `{error}`.
//! - Whoever can read the object or the path reads and writes there.

use crate::acl::{Actor, Level, HOST_ROOT};
use crate::config::AuthMode;
use crate::error::*;
use crate::fsutil::join_root;
use crate::namespace::Node;
use crate::ndm::Principal;
use crate::state::SharedState;
use crate::types::{Envelope, Locator};
use axum::http::HeaderMap;
use ndn_lib::{ChunkId, ObjId, CHUNK_DEFAULT_SIZE};
use serde_json::{json, Map, Value};

pub const FEATURE: &str = "rating";
pub const NS: &str = "rating";
const LOCAL_RATER: &str = "local";
const MAX_RATER_LEN: usize = 256;

pub async fn dispatch(state: &SharedState, actor: &Actor, method: &str, env: &Envelope, headers: &HeaderMap) -> NfsResult<Value> {
    match method {
        "rating.set" => op_set(state, actor, env, headers).await,
        "rating.get" => op_get(state, actor, env, headers).await,
        other => Err(NfsError::new(ErrorCode::Unsupported, format!("unknown method '{other}'"))),
    }
}

/// The caller's own rater key; a service has none.
fn own_rater(state: &SharedState, actor: &Actor) -> Option<String> {
    match actor {
        Actor::User(u) | Actor::Admin(Some(u)) => Some(u.clone()),
        Actor::Admin(None) if matches!(state.config.auth, AuthMode::Disabled) => Some(LOCAL_RATER.into()),
        _ => None,
    }
}

fn rater_for_write(state: &SharedState, actor: &Actor, given: Option<&Value>) -> NfsResult<String> {
    let given = match given.filter(|v| !v.is_null()) {
        None => None,
        Some(v) => {
            let r = v.as_str().ok_or_else(|| invalid("rater must be a string"))?;
            if r.is_empty() || r.len() > MAX_RATER_LEN || r.chars().any(char::is_control) {
                return Err(invalid("rater must be a user id or a DID"));
            }
            Some(r.to_string())
        }
    };
    match (actor, own_rater(state, actor), given) {
        (Actor::Delegated { .. } | Actor::Anonymous, _, _) => Err(crate::access::denied("rate", actor)),
        (_, Some(me), None) => Ok(me),
        (_, Some(me), Some(r)) if r == me => Ok(me),
        (Actor::Admin(None), _, Some(r)) => Ok(r),
        (Actor::Admin(None), None, None) => Err(invalid("a service rates for someone: give rater")),
        _ => Err(NfsError::new(ErrorCode::PermissionDenied, "you can only change your own rating").with("reason", json!("not_own_rating"))),
    }
}

fn value_of(args: &Value) -> NfsResult<Option<u64>> {
    match args.get("value") {
        None => Err(invalid("rating.set requires value (0–5, or null to clear)")),
        Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().filter(|n| *n <= 5).map(Some).ok_or_else(|| invalid("value must be a whole number from 0 to 5, or null")),
    }
}

/// The content ID a local file's ratings hang on (`hash`: its whole-file SHA-256, hex).
pub fn local_anchor(size: u64, hash: &str) -> NfsResult<String> {
    if size > CHUNK_DEFAULT_SIZE {
        return Ok(format!("obj:sha256:{hash}"));
    }
    let raw = hex::decode(hash).map_err(|e| internal(format!("bad content hash: {e}")))?;
    Ok(ChunkId::from_mix256_result(size, &raw).to_string())
}

async fn principal(state: &SharedState, headers: &HeaderMap) -> NfsResult<Principal> {
    crate::ndm::principal(state, headers)
        .await
        .map_err(|_| NfsError::new(ErrorCode::PermissionDenied, "a valid session token is required"))
}

async fn anchor_of_obj(state: &SharedState, principal: &NfsResult<Principal>, obj: &str) -> NfsResult<String> {
    let id = ObjId::new(obj).map_err(|e| invalid(format!("bad obj: {e}")))?;
    if !(id.is_file_object() || id.is_chunk() || id.is_chunk_list()) {
        return Err(invalid("the object holds no file content"));
    }
    let principal = principal.as_ref().map_err(Clone::clone)?;
    if !crate::ndm::may_read(state, principal, &id.to_string()).await {
        return Err(NfsError::new(ErrorCode::PermissionDenied, format!("not allowed to read {obj}")));
    }
    content_id(state, &id).await
}

async fn content_id(state: &SharedState, id: &ObjId) -> NfsResult<String> {
    let store = state.share.store(&state.config).await?;
    let content = crate::preview::content_of(store, id).await.map_err(|e| not_found(e.message))?;
    Ok(content.to_string())
}

async fn anchor_of_at(state: &SharedState, actor: &Actor, at: &Locator) -> NfsResult<String> {
    let node = state.resolve_for(actor, at, Level::Read, "read")?;
    match &node {
        Node::Native { root, .. } if root == HOST_ROOT => Err(crate::access::host_unsupported("Rating")),
        Node::Native { meta, .. } if meta.special => Err(invalid("device files, FIFOs and sockets cannot be rated")),
        Node::Native { root, rel, meta, anchored } if meta.kind == "file" || meta.kind == "symlink" => {
            let cfg = state.config.root(root).ok_or_else(|| stale("root gone"))?;
            let full = join_root(&cfg.path, rel);
            if meta.kind == "symlink" {
                state.require_symlink_target(actor, &full)?;
            }
            let size = tokio::fs::metadata(&full).await?.len();
            let committed = match anchored {
                Some(e) if meta.kind == "file" => state
                    .db
                    .anchor_get(e.node_id)?
                    .filter(|a| a.size == Some(meta.size as i64) && a.mtime == Some(meta.mtime))
                    .and_then(|a| a.full_hash),
                _ => None,
            };
            let hash = match committed {
                Some(h) => h,
                None => {
                    let id = crate::preview::native_obj_id(&state.db, &format!("{root}/{rel}"), &full).await?;
                    id.strip_prefix("sha256:").map(str::to_string).ok_or_else(|| internal("unexpected content digest"))?
                }
            };
            local_anchor(size, &hash)
        }
        Node::Projection(p) => match &p.at {
            crate::bucket::projection::ProjAt::File { binding, .. } => {
                let id = ObjId::new(binding.obj_id.as_deref().unwrap_or_default()).map_err(|e| invalid(e.to_string()))?;
                content_id(state, &id).await
            }
            _ => Err(invalid("only files can be rated")),
        },
        Node::Archive(_) => Err(invalid("files inside an archive cannot be rated")),
        _ => Err(invalid("only files can be rated")),
    }
}

fn ratings_of(state: &SharedState, anchor: &str, mine: Option<&str>) -> NfsResult<Value> {
    let mut ratings = Map::new();
    for row in state.db.meta_get(&[anchor.to_string()], &[NS.to_string()])? {
        if row.value.is_u64() {
            ratings.insert(row.key, row.value);
        }
    }
    let own = mine.and_then(|m| ratings.get(m).cloned()).unwrap_or(Value::Null);
    Ok(json!({"anchor": anchor, "ratings": ratings, "mine": own}))
}

async fn op_set(state: &SharedState, actor: &Actor, env: &Envelope, headers: &HeaderMap) -> NfsResult<Value> {
    let args = &env.args;
    let value = value_of(args)?;
    let rater = rater_for_write(state, actor, args.get("rater"))?;
    let anchor = match (args.get("obj").filter(|v| !v.is_null()), &env.at) {
        (Some(_), Some(_)) => return Err(invalid("rating.set takes obj or at, not both")),
        (Some(obj), None) => {
            let obj = obj.as_str().ok_or_else(|| invalid("obj must be an object id"))?;
            anchor_of_obj(state, &principal(state, headers).await, obj).await?
        }
        (None, Some(at)) => anchor_of_at(state, actor, at).await?,
        (None, None) => return Err(invalid("rating.set requires obj or at")),
    };
    match value {
        Some(v) => {
            let kind = if own_rater(state, actor).as_deref() == Some(rater.as_str()) { "user" } else { "service" };
            state.db.meta_set(&anchor, NS, &rater, &json!(v), &json!({"kind": kind, "at": crate::fsutil::unix_now()}), "private")?;
        }
        None => state.db.meta_delete(&anchor, NS, &rater)?,
    }
    let mut out = ratings_of(state, &anchor, Some(&rater))?;
    out["rater"] = json!(rater);
    Ok(out)
}

async fn op_get(state: &SharedState, actor: &Actor, env: &Envelope, headers: &HeaderMap) -> NfsResult<Value> {
    if matches!(actor, Actor::Anonymous | Actor::Delegated { .. }) {
        return Err(crate::access::denied("read", actor));
    }
    let list = |key: &str| -> NfsResult<Vec<Value>> {
        match env.args.get(key) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(a)) => Ok(a.clone()),
            Some(_) => Err(invalid(format!("{key} must be an array"))),
        }
    };
    let (objs, ats) = (list("objs")?, list("ats")?);
    if objs.len() + ats.len() > state.config.max_list {
        return Err(invalid(format!("too many items (max {})", state.config.max_list)));
    }
    let mine = own_rater(state, actor);
    let caller = if objs.is_empty() { Err(internal("unused")) } else { principal(state, headers).await };
    let mut items = Vec::with_capacity(objs.len() + ats.len());
    for obj in &objs {
        let anchor = match obj.as_str() {
            Some(obj) => anchor_of_obj(state, &caller, obj).await,
            None => Err(invalid("objs[] holds object ids")),
        };
        items.push(item(state, anchor, mine.as_deref(), "obj", obj));
    }
    for at in &ats {
        let anchor = match serde_json::from_value::<Locator>(at.clone()) {
            Ok(loc) if at.is_object() => anchor_of_at(state, actor, &loc).await,
            _ => Err(invalid("ats[] holds locators")),
        };
        items.push(item(state, anchor, mine.as_deref(), "at", at));
    }
    Ok(json!({"items": items}))
}

fn item(state: &SharedState, anchor: NfsResult<String>, mine: Option<&str>, key: &str, input: &Value) -> Value {
    let mut out = match anchor.and_then(|a| ratings_of(state, &a, mine)) {
        Ok(v) => v,
        Err(e) => json!({"error": e.to_json()}),
    };
    out[key] = input.clone();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_files_anchor_on_the_chunk_id_a_cyfile_holds() {
        use sha2::Digest;
        let data = b"a small photo";
        let hash = hex::encode(sha2::Sha256::digest(data));
        let chunk = ndn_lib::ChunkHasher::new(None).unwrap().calc_mix_chunk_id_from_bytes(data).unwrap();
        assert_eq!(local_anchor(data.len() as u64, &hash).unwrap(), chunk.to_string());
        assert!(chunk.to_string().starts_with("mix256:"));
        assert_eq!(local_anchor(CHUNK_DEFAULT_SIZE + 1, &hash).unwrap(), format!("obj:sha256:{hash}"));
    }
}
