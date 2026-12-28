//! Presence (UI 框架 PRD §4.2, §12, K2): what the list of online members shows of one person to one reader. The
//! connections themselves live in the server's memory and never enter the document's history; this module judges,
//! against the Workspace's permissions as they are now, on which Surface a person may be shown and whose groups a
//! reader may see (Q6: a manager sees everyone's, anyone else only its own — listing others' groups would disclose
//! memberships a non-manager may not list).

use crate::acl::judge;
use crate::docdb::db_err;
use crate::workspace::{Caller, CallerClass, Workspace};
use aiworkspace_core::access::Cap;
use aiworkspace_core::model::{ReadCtx, TYPE_CONTAINER};
use aiworkspace_core::value::{format_utc_ms, parse_datetime_ms};
use aiworkspace_core::{WsError, WsResult};
use rusqlite::params;
use serde_json::{json, Value};

/// Longest entity id a presence report may name.
const MAX_ID_LEN: usize = 128;
const LOCATION_TTL_MS: i64 = 86_400_000;

/// One online person as the server knows it: its caller at its latest heartbeat (memberships settled then) and the
/// Surface its most recently active window reported.
pub struct PresenceInput<'a> {
    pub caller: &'a Caller,
    pub surface_id: Option<&'a str>,
}

impl Workspace {
    pub fn map_locations(&self, caller: &Caller, id: &str, change: Option<&Value>) -> WsResult<Value> {
        let access = self.require_ws_any(caller)?;
        let now_ms = (self.clock)();
        let now = format_utc_ms(now_ms);
        let ctx = self.ctx(&now);
        let missing = || WsError::not_found("map not found");
        let map = ctx.entity(id)?.ok_or_else(missing)?;
        if !map.alive() || map.type_id != TYPE_CONTAINER || map.payload.get("kind").and_then(Value::as_str) != Some("map") || !access.can_read(&ctx, &map)? {
            return Err(missing());
        }
        let subject = format!("@map-locations:{}:{id}:{}", self.epoch, map.created_seq);
        let can_share = matches!(caller.class, CallerClass::Account { .. } | CallerClass::External { .. }) && caller.macro_of.is_none() && self.purpose().is_none();
        if let Some(point) = change {
            if !can_share {
                return Err(WsError::denied("sign in to share your location"));
            }
            let key = format!("block:{id}/location/{}", caller.principal);
            if point.is_null() {
                self.local.execute("DELETE FROM user_state WHERE subject = ?1 AND key = ?2", params![subject, key]).map_err(db_err)?;
            } else {
                let coordinate = |name: &str, max: f64| {
                    point[name].as_f64().filter(|v| v.abs() <= max).ok_or_else(|| WsError::invalid_op(format!("invalid {name}")))
                };
                let lat = coordinate("lat", 90.0)?;
                let lon = coordinate("lon", 180.0)?;
                let avatar = point["avatar"].as_str().filter(|url| {
                    url.len() <= 16_384 && url.strip_prefix("data:image/jpeg;base64,").is_some_and(|data| {
                        data.starts_with("/9j/") && data.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
                    })
                });
                let value = json!({ "principal": caller.principal, "lat": lat, "lon": lon, "avatar": avatar });
                self.local.execute(
                    "INSERT OR REPLACE INTO user_state (subject, key, value_json, revision, updated_at) VALUES (?1, ?2, ?3, 1, ?4)",
                    params![subject, key, value.to_string(), now],
                ).map_err(db_err)?;
            }
        }
        let mut query = self.local.prepare(
            "SELECT value_json, updated_at FROM user_state WHERE subject = ?1 AND updated_at > ?2 ORDER BY updated_at DESC, key"
        ).map_err(db_err)?;
        let mut rows = query.query(params![subject, format_utc_ms(now_ms - LOCATION_TTL_MS)]).map_err(db_err)?;
        let mut locations = Vec::new();
        while let Some(row) = rows.next().map_err(db_err)? {
            let text: String = row.get(0).map_err(db_err)?;
            let at: String = row.get(1).map_err(db_err)?;
            let mut location: Value = serde_json::from_str(&text).map_err(|e| WsError::io(e.to_string()))?;
            let shared_ms = parse_datetime_ms(&at).ok_or_else(|| WsError::io("invalid location time"))?;
            location["shared_ms"] = json!(shared_ms);
            location["expires_ms"] = json!(shared_ms + LOCATION_TTL_MS);
            locations.push(location);
        }
        Ok(json!({ "ok": true, "locations": locations, "can_share": can_share, "server_ms": now_ms }))
    }

    pub(crate) fn expire_map_locations(&self) -> WsResult<()> {
        self.local.execute(
            "DELETE FROM user_state WHERE subject GLOB '@map-locations:*' AND updated_at <= ?1",
            [format_utc_ms((self.clock)() - LOCATION_TTL_MS)],
        ).map_err(db_err)?;
        Ok(())
    }

    /// `surface_id` when it names a live Surface `caller` may read; `None` otherwise (a deleted, unreadable or
    /// unknown one is not shown).
    pub fn readable_surface(&self, caller: &Caller, surface_id: &str) -> WsResult<Option<String>> {
        if surface_id.is_empty() || surface_id.len() > MAX_ID_LEN {
            return Ok(None);
        }
        let access = self.require_ws_any(caller)?;
        let now = self.now();
        let ctx = self.ctx(&now);
        let Some(e) = ctx.entity(surface_id)? else { return Ok(None) };
        let surface = e.alive() && e.type_id == TYPE_CONTAINER && e.payload.get("kind").and_then(Value::as_str) == Some("surface");
        Ok((surface && access.can_read(&ctx, &e)?).then(|| surface_id.to_string()))
    }

    /// Each person as `viewer` sees it, in the given order: `principal`, `self`, `surface_id` (only a Surface the viewer
    /// may read too) and — to a manager, or about the viewer itself — `owner` and `groups` (`[{ group_id, title }]`, the
    /// logical groups it belongs to now). A membership that cannot be settled leaves both out.
    pub fn presence_view(&self, viewer: &Caller, people: &[PresenceInput]) -> WsResult<Vec<Value>> {
        let access = self.require_ws_any(viewer)?;
        let manages = access.ws_caps.has(Cap::Manage);
        let data = self.acl_data()?;
        let now = self.now();
        let ctx = self.ctx(&now);
        let mut out = Vec::with_capacity(people.len());
        for p in people {
            let me = p.caller.principal == viewer.principal;
            let surface = match p.surface_id {
                Some(id) if me => Some(id.to_string()),
                Some(id) => match ctx.entity(id)? {
                    Some(e) if e.alive() && access.can_read(&ctx, &e)? => Some(id.to_string()),
                    _ => None,
                },
                None => None,
            };
            let mut v = json!({ "principal": p.caller.principal, "self": me, "guest": p.caller.is_guest(), "surface_id": surface });
            if manages || me {
                if let Ok(j) = judge(&data, p.caller) {
                    let groups: Vec<Value> = j
                        .groups
                        .keys()
                        .filter_map(|g| data.groups.get(g))
                        .map(|g| json!({ "group_id": g.group_id, "title": if g.title.is_empty() { &g.group_id } else { &g.title } }))
                        .collect();
                    v["owner"] = json!(j.owner);
                    v["groups"] = json!(groups);
                }
            }
            out.push(v);
        }
        Ok(out)
    }
}
