//! Directories a user lets one of their Apps read while they are away
//! (design/nfs_server/nfs-bucket-design.md §9). The App keeps using its own session and names the
//! grant with it, so a leaked id opens nothing. What it reaches is what the issuer may do there
//! right now, cut down to the granted directory and to `list` / `read`. With `read` it may also share what is in there (share/rpc.rs).

use crate::access::{denied, host_unsupported};
use crate::acl::{Actor, Level, HOST_ROOT};
use crate::auth::is_zone_owner;
use crate::config::AuthMode;
use crate::error::*;
use crate::filedb::AppGrant;
use crate::fsutil::unix_now;
use crate::namespace::{canonical_path, Node};
use crate::state::AppState;
use crate::types::{Locator, WireRef};
use buckyos_api::AppInstanceId;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const FEATURE: &str = "grant.app";

const LIST: &str = "list";
const READ: &str = "read";
const DAY_SECS: i64 = 24 * 3600;
const DEFAULT_TTL_SECS: i64 = 30 * DAY_SECS;
const MAX_TTL_SECS: i64 = 365 * DAY_SECS;
/// How long a passed account and installation check is reused; well below the 60 s in which a
/// revocation has to arrive.
const INSTANCE_TTL: Duration = Duration::from_secs(30);

/// App instances whose account is active and whose App is installed, and when that was seen.
#[derive(Default)]
pub struct InstanceChecks(Mutex<HashMap<String, Instant>>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GrantArgs {
    subtree: Option<Locator>,
    r#ref: Option<WireRef>,
    app_instance: String,
    ops: Option<Vec<String>>,
    ttl: Option<i64>,
}

/// The operation a file-plane method needs from a grant; `None` is never granted.
fn needed_op(method: &str) -> Option<&'static str> {
    match method {
        "resolve" | "stat" | "list" | "batch" => Some(LIST),
        "read" | "repr" | "get_repr" => Some(READ),
        _ => None,
    }
}

fn split_subtree(subtree: &str) -> NfsResult<(&str, &str)> {
    let path = subtree.strip_prefix("cyfs:///").ok_or_else(|| internal(format!("bad grant path '{subtree}'")))?;
    Ok(path.split_once('/').unwrap_or((path, "")))
}

fn refused(reason: &str, message: &str) -> NfsError {
    NfsError::new(ErrorCode::PermissionDenied, message).with("reason", json!(reason))
}

fn wire(g: &AppGrant) -> Value {
    json!({
        "cap_id": g.cap_id,
        "subtree": g.subtree,
        "app_instance": g.app_instance,
        "issuer": g.issuer,
        "ops": g.ops,
        "created_at": g.created_at,
        "expires_at": g.expires_at,
    })
}

/// The account is active and the App still installed. Unknown is not a yes.
async fn check_instance(state: &AppState, instance: &str, reuse: bool) -> NfsResult<()> {
    if !matches!(state.config.auth, AuthMode::Runtime) {
        return Ok(());
    }
    let seen = state.instance_checks.0.lock().unwrap().get(instance).copied();
    if reuse && seen.is_some_and(|at| at.elapsed() < INSTANCE_TTL) {
        return Ok(());
    }
    state.instance_checks.0.lock().unwrap().remove(instance);
    let unknown = |e: String| {
        NfsError::new(ErrorCode::Unavailable, format!("cannot check the app grant now: {e}")).with("reason", json!("grant_check_unavailable"))
    };
    let id: AppInstanceId = instance.parse().map_err(invalid)?;
    let runtime = buckyos_api::get_buckyos_api_runtime().map_err(|e| unknown(e.to_string()))?;
    let client = runtime.get_system_config_client().await.map_err(|e| unknown(e.to_string()))?;
    match buckyos_api::check_app_runtime_session(&client, &id).await {
        Ok(_) => {
            state.instance_checks.0.lock().unwrap().insert(instance.to_string(), Instant::now());
            Ok(())
        }
        Err(kRPC::RPCErrors::NoPermission(_)) => Err(refused("not_granted", "the user's account or the app is no longer active")),
        Err(e) => Err(unknown(e.to_string())),
    }
}

async fn issuer_actor(state: &AppState, issuer: &str) -> Actor {
    if is_zone_owner(state, issuer).await {
        Actor::Admin(Some(issuer.to_string()))
    } else {
        Actor::User(issuer.to_string())
    }
}

/// The App session `app` using the grant `cap_id` for `method`.
pub async fn actor_for(state: &AppState, app: &str, cap_id: &str, method: &str) -> NfsResult<Actor> {
    let grant = state
        .db
        .app_grant(cap_id)?
        .filter(|g| app.strip_prefix("app:") == Some(&g.app_instance))
        .ok_or_else(|| refused("not_granted", "this app was not granted access"))?;
    if grant.revoked {
        return Err(refused("grant_revoked", "the user ended this access"));
    }
    if grant.expires_at <= unix_now() {
        return Err(refused("grant_expired", "this access has expired"));
    }
    let op = needed_op(method);
    if !op.is_some_and(|op| grant.ops.iter().any(|o| o == op)) {
        return Err(refused("not_granted", &format!("'{method}' is not part of this access")).with("required_op", json!(op.unwrap_or(method))));
    }
    check_instance(state, &grant.app_instance, true).await?;
    let (root, rel) = split_subtree(&grant.subtree)?;
    let actor = Actor::Granted {
        cap_id: grant.cap_id.clone(),
        app: app.to_string(),
        issuer: Box::new(issuer_actor(state, &grant.issuer).await),
        root: root.to_string(),
        rel: rel.to_string(),
        read: grant.ops.iter().any(|o| o == READ),
    };
    if state.acls.level(&actor, root, rel) < Level::Read {
        return Err(refused("not_granted", "the user who granted this access can no longer read the folder"));
    }
    Ok(actor)
}

impl AppState {
    /// The user lets their own App read a directory. Granting it again renews the same grant.
    pub async fn op_grant(&self, actor: &Actor, args: &Value) -> NfsResult<Value> {
        let a: GrantArgs = serde_json::from_value(args.clone()).map_err(|e| invalid(format!("bad grant args: {e}")))?;
        let (Actor::Admin(Some(issuer)) | Actor::User(issuer)) = actor else {
            return Err(denied("manage", actor));
        };
        let node = match (&a.subtree, &a.r#ref) {
            (Some(at), None) => self.resolve_for(actor, at, Level::Read, "read")?,
            (None, Some(r)) => self.resolve_ref_for(actor, r, Level::Read, "read")?,
            _ => return Err(invalid("grant requires subtree or ref")),
        };
        let (root, rel) = match &node {
            Node::Native { root, .. } if root == HOST_ROOT => return Err(host_unsupported("An app grant")),
            Node::Native { root, rel, meta, .. } if meta.kind == "dir" => (root.clone(), rel.clone()),
            _ => return Err(invalid("only a folder of the Zone's files can be granted")),
        };
        let instance: AppInstanceId = a.app_instance.parse().map_err(|e| invalid(format!("app_instance: {e}")))?;
        if instance.owner_user_id() != issuer {
            return Err(invalid("a folder can only be granted to an app of your own").with("reason", json!("other_users_app")));
        }
        let mut ops = a.ops.unwrap_or_else(|| vec![LIST.to_string(), READ.to_string()]);
        ops.sort();
        ops.dedup();
        if !ops.iter().any(|o| o == LIST) || ops.iter().any(|o| o != LIST && o != READ) {
            return Err(invalid("ops must be [\"list\"] or [\"list\", \"read\"]"));
        }
        let ttl = a.ttl.unwrap_or(DEFAULT_TTL_SECS);
        if !(1..=MAX_TTL_SECS).contains(&ttl) {
            return Err(invalid(format!("ttl must be 1 to {MAX_TTL_SECS} seconds")));
        }
        let app_instance = instance.to_string();
        // As the App will see it: a folder behind a symlink is reachable for the owner only.
        let granted = Actor::Granted {
            cap_id: String::new(),
            app: format!("app:{app_instance}"),
            issuer: Box::new(actor.clone()),
            root: root.clone(),
            rel: rel.clone(),
            read: true,
        };
        self.require(&granted, &node, Level::Read, "read")?;
        check_instance(self, &app_instance, false).await?;
        let now = unix_now();
        let saved = self.db.app_grant_put(&AppGrant {
            cap_id: format!("cap_{}", uuid::Uuid::new_v4().simple()),
            subtree: canonical_path(&root, &rel),
            ops,
            issuer: issuer.clone(),
            app_instance,
            created_at: now,
            expires_at: now + ttl,
            revoked: false,
        })?;
        log::info!("grant-audit user={} op=grant cap={} app={} path={} ops={:?} expires_at={}",
            actor.label(), saved.cap_id, saved.app_instance, saved.subtree, saved.ops, saved.expires_at);
        Ok(wire(&saved))
    }

    /// Its issuer, or whoever manages the folder.
    fn may_end_grant(&self, actor: &Actor, g: &AppGrant) -> bool {
        matches!(actor, Actor::Admin(Some(u)) | Actor::User(u) if *u == g.issuer)
            || split_subtree(&g.subtree).is_ok_and(|(root, rel)| self.acls.level(actor, root, rel) >= Level::Manage)
    }

    pub fn op_revoke(&self, actor: &Actor, args: &Value) -> NfsResult<Value> {
        let cap_id = args["cap_id"].as_str().ok_or_else(|| invalid("revoke requires cap_id"))?;
        let grant = self
            .db
            .app_grant(cap_id)?
            .filter(|g| self.may_end_grant(actor, g))
            .ok_or_else(|| not_found(format!("grant '{cap_id}' not found")))?;
        self.db.app_grant_revoke(cap_id)?;
        log::info!("grant-audit user={} op=revoke cap={} app={} path={}", actor.label(), cap_id, grant.app_instance, grant.subtree);
        Ok(json!({ "revoked": cap_id }))
    }

    /// Which Apps can read which folders now.
    pub fn op_list_grants(&self, actor: &Actor) -> NfsResult<Value> {
        if matches!(actor, Actor::Anonymous) {
            return Err(denied("manage", actor));
        }
        let grants: Vec<Value> = self.db.app_grants_live()?.iter().filter(|g| self.may_end_grant(actor, g)).map(wire).collect();
        Ok(json!({ "grants": grants }))
    }

    pub fn end_app_grants(&self, app_instance: &str) -> NfsResult<()> {
        self.instance_checks.0.lock().unwrap().remove(app_instance);
        let ended = self.db.app_grants_revoke_instance(app_instance)?;
        if ended > 0 {
            log::info!("grant-audit user=system op=uninstall app={app_instance} ended={ended}");
        }
        Ok(())
    }
}
