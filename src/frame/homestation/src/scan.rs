//! Inbox scan, relations and events (spider-garden TODO §3.8, contract K9): the HomeStation
//! Goal's `hs-scan` job asks what to scan, and writes back verdicts of the rules with `scan`,
//! relations between objects and events (a group of `in_event` relations). Gardens' `events.json`
//! and later "related coverage" read the same tables.

use crate::db::Conn;
use crate::error::{bad, HsResult};
use crate::protocol::{normalize_obj_id, obj_type_of};
use crate::rules::{facts, in_list, load_negatives, scope_ids, verdict, when_hit, Facts, ListRule, RuleCtx};
use crate::{new_id, now_ms, Station};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub const RELATION_KINDS: &[&str] = &["same_event", "follow_up", "rebuts", "same_story_revised"];
/// Membership of an object (`a`) in an event (`b`); `why` is what the object adds.
pub const IN_EVENT: &str = "in_event";
pub const MAX_EVENTS: i64 = 500;
const CONTEXT_MS: i64 = 14 * 86_400_000;
const MAX_BATCH: usize = 30;

#[derive(Debug, Clone, Deserialize)]
pub struct VerdictInput {
    pub rule_id: String,
    pub rev: u64,
    pub obj_id: String,
    pub hit: bool,
    #[serde(default)]
    pub why: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RelationInput {
    pub a: String,
    pub b: String,
    pub kind: String,
    #[serde(default)]
    pub why: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EventMemberInput {
    pub obj_id: String,
    #[serde(default)]
    pub adds: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EventInput {
    #[serde(default)]
    pub id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub members: Vec<EventMemberInput>,
}

/// An event with its members, oldest member first.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EventRow {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub updated_at: i64,
    pub members: Vec<EventMember>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EventMember {
    pub obj_id: String,
    pub adds: Option<String>,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Relation {
    pub a: String,
    pub b: String,
    pub kind: String,
    pub why: Option<String>,
    pub by: String,
    pub at: i64,
}

fn cut(s: &str, n: usize) -> String {
    s.trim().chars().take(n).collect()
}

fn check_obj(id: &str) -> HsResult<String> {
    let id = normalize_obj_id(id);
    obj_type_of(&id).ok_or_else(|| bad(format!("homestation.scan.objId: {id}")))?;
    Ok(id)
}

pub fn put_relation(conn: &Conn, a: &str, b: &str, kind: &str, why: Option<&str>, by: &str, now: i64) -> HsResult<()> {
    conn.execute(
        "INSERT INTO relations(owner, a, b, kind, why, by_did, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(owner, a, b, kind) DO UPDATE SET why=excluded.why, by_did=excluded.by_did, at=excluded.at",
        params![conn.owner, a, b, kind, why, by, now],
    )?;
    Ok(())
}

/// Relations an object takes part in, either side; `in_event` included.
pub fn relations_of(conn: &Conn, obj_id: &str) -> HsResult<Vec<Relation>> {
    let mut stmt = conn.prepare("SELECT a, b, kind, why, by_did, at FROM relations WHERE owner=?1 AND (a=?2 OR b=?2) ORDER BY at")?;
    let rows = stmt
        .query_map(params![conn.owner, obj_id], |r| Ok(Relation { a: r.get(0)?, b: r.get(1)?, kind: r.get(2)?, why: r.get(3)?, by: r.get(4)?, at: r.get(5)? }))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Events updated since `since` (ms), newest first, each with its `in_event` members.
pub fn list_events(conn: &Conn, since: i64, limit: usize) -> HsResult<Vec<EventRow>> {
    let mut stmt = conn.prepare("SELECT id, title, summary, updated_at FROM events WHERE owner=?1 AND updated_at>=?2 ORDER BY updated_at DESC LIMIT ?3")?;
    let mut events = stmt
        .query_map(params![conn.owner, since, limit as i64], |r| Ok(EventRow { id: r.get(0)?, title: r.get(1)?, summary: r.get(2)?, updated_at: r.get(3)?, members: vec![] }))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut stmt = conn.prepare("SELECT a, why, at FROM relations WHERE owner=?1 AND b=?2 AND kind=?3 ORDER BY at, a")?;
    for event in &mut events {
        event.members = stmt
            .query_map(params![conn.owner, event.id, IN_EVENT], |r| Ok(EventMember { obj_id: r.get(0)?, adds: r.get(1)?, at: r.get(2)? }))?
            .collect::<Result<Vec<_>, _>>()?;
    }
    Ok(events)
}

/// A corrected object: its relations, event memberships and scan verdicts move to the new version.
pub fn move_object(conn: &Conn, old: &str, new: &str) -> HsResult<()> {
    for sql in [
        "UPDATE OR IGNORE relations SET a=?3 WHERE owner=?1 AND a=?2",
        "UPDATE OR IGNORE relations SET b=?3 WHERE owner=?1 AND b=?2",
        "DELETE FROM relations WHERE owner=?1 AND (a=?2 OR b=?2 OR (a=?3 AND b=?3))",
        "UPDATE OR IGNORE scan_verdicts SET obj_id=?3 WHERE owner=?1 AND obj_id=?2",
    ] {
        conn.execute(sql, params![conn.owner, old, new])?;
    }
    conn.execute("DELETE FROM scan_verdicts WHERE owner=?1 AND obj_id=?2", params![conn.owner, old])?;
    Ok(())
}

/// Objects among `ids` that meet a scan rule's `when` but have no verdict for its `rev` yet,
/// with those rules (not counting negatives and objects already in the rule's list).
pub(crate) fn scan_needs(conn: &Conn, ctx: &RuleCtx, rules: &[ListRule], ids: &[String]) -> HsResult<Vec<(String, Vec<String>)>> {
    let rules: Vec<&ListRule> = rules.iter().filter(|r| r.scan.is_some()).collect();
    let mut out = Vec::new();
    if rules.is_empty() {
        return Ok(out);
    }
    for id in ids {
        let Some(f) = facts(conn, id)? else { continue };
        let mut need = Vec::new();
        for rule in &rules {
            if ctx.negative(&rule.list, id) || when_hit(&rule.when, &f, ctx.now).is_none() || verdict(conn, &rule.id, rule.rev, id)?.is_some() || in_list(conn, &rule.list, id)? {
                continue;
            }
            need.push(rule.id.clone());
        }
        if !need.is_empty() {
            out.push((id.clone(), need));
        }
    }
    Ok(out)
}

/// Body text without the title and summary in front.
fn body_only(f: &Facts) -> String {
    let rest = f.body.strip_prefix(f.title.as_str()).unwrap_or(&f.body).trim_start();
    let rest = rest.strip_prefix(f.summary.as_str()).unwrap_or(rest).trim_start();
    rest.to_string()
}

impl Station {
    /// `scan.pending`: the next batch for the scan job (K9).
    pub async fn scan_pending(&self, limit: usize) -> HsResult<Value> {
        let settings = self.settings().await?;
        let limit = limit.clamp(1, MAX_BATCH);
        self.db
            .call(move |c| {
                let ctx = RuleCtx::load(c, &settings)?;
                let since = ctx.now - CONTEXT_MS;
                let scan_rules: Vec<ListRule> = ctx.rules.iter().filter(|r| r.scan.is_some()).cloned().collect();
                let scope = scope_ids(c)?;
                let needs: HashMap<String, Vec<String>> = scan_needs(c, &ctx, &scan_rules, &scope)?.into_iter().collect();
                let mut stmt = c.prepare(
                    "SELECT obj_id FROM candidates WHERE owner=?1 AND related_at IS NULL AND selection!='dropped' AND arrived_at>=?2 ORDER BY arrived_at DESC",
                )?;
                let relate: Vec<String> = stmt.query_map(params![c.owner, since], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                let relate_set: HashSet<&String> = relate.iter().collect();
                let mut order: Vec<&String> = scope.iter().filter(|id| needs.contains_key(*id) || relate_set.contains(id)).collect();
                for id in &relate {
                    if !order.contains(&id) {
                        order.push(id);
                    }
                }
                let mut items = Vec::new();
                let mut used = HashSet::new();
                for id in order.iter().take(limit) {
                    let Some(f) = facts(c, id)? else { continue };
                    let rules = needs.get(*id).cloned().unwrap_or_default();
                    used.extend(rules.iter().cloned());
                    items.push(json!({
                        "obj_id": id, "title": f.title, "summary": f.summary, "text": cut(&body_only(&f), 1500), "source": f.source_label,
                        "tags": f.tags, "at": f.at_ms, "rules": rules, "relate": relate_set.contains(id),
                    }));
                }
                let mut rules = Vec::new();
                for rule in scan_rules.iter().filter(|r| used.contains(&r.id)) {
                    let mut negatives = load_negatives(c, &rule.list)?;
                    negatives.reverse();
                    let titles: Vec<String> = negatives.into_iter().filter(|n| !n.title.is_empty()).take(10).map(|n| n.title).collect();
                    rules.push(json!({ "id": rule.id, "rev": rule.rev, "criterion": rule.scan.as_ref().map(|s| s.criterion.clone()), "negatives": titles }));
                }
                let events: Vec<Value> =
                    list_events(c, since, 50)?.into_iter().map(|e| json!({ "id": e.id, "title": e.title, "summary": e.summary, "updated_at": e.updated_at })).collect();
                let mut stmt = c.prepare("SELECT obj_id FROM candidates WHERE owner=?1 AND selection!='dropped' AND arrived_at>=?2 ORDER BY arrived_at DESC LIMIT 100")?;
                let recent_ids = stmt.query_map(params![c.owner, since], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                let mut recent = Vec::new();
                for id in recent_ids {
                    if let Some(f) = facts(c, &id)? {
                        recent.push(json!({ "obj_id": id, "title": f.title, "source": f.source_label, "at": f.at_ms }));
                    }
                }
                Ok(json!({ "rules": rules, "items": items, "context": { "events": events, "recent": recent }, "pending": order.len() }))
            })
            .await
    }

    /// `scan.put`: verdicts of the rules' current `rev` (others are ignored), the objects whose
    /// relations were analysed, then the scan rules matched again. Returns `{written, admitted}`.
    pub async fn scan_put(&self, verdicts: Vec<VerdictInput>, seen: Vec<String>) -> HsResult<Value> {
        let settings = self.settings().await?;
        let (feed, written, mut admitted) = self
            .db
            .call(move |c| {
                let tx = c.transaction()?;
                let ctx = RuleCtx::load(&tx, &settings)?;
                let mut written = 0;
                let mut hits: Vec<String> = Vec::new();
                let mut rules: Vec<String> = Vec::new();
                for v in &verdicts {
                    let Some(rule) = ctx.rules.iter().find(|r| r.id == v.rule_id && r.scan.is_some() && r.rev == v.rev) else { continue };
                    let obj_id = check_obj(&v.obj_id)?;
                    tx.execute(
                        "INSERT INTO scan_verdicts(owner, rule_id, rev, obj_id, hit, why, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                         ON CONFLICT(owner, rule_id, obj_id) DO UPDATE SET rev=excluded.rev, hit=excluded.hit, why=excluded.why, at=excluded.at",
                        params![tx.owner, rule.id, rule.rev as i64, obj_id, v.hit, v.why.as_deref().map(|w| cut(w, 300)), ctx.now],
                    )?;
                    written += 1;
                    if v.hit {
                        if !hits.contains(&obj_id) {
                            hits.push(obj_id);
                        }
                        if !rules.contains(&rule.id) {
                            rules.push(rule.id.clone());
                        }
                    }
                }
                for id in &seen {
                    tx.execute("UPDATE candidates SET related_at=?2 WHERE obj_id=?1 AND owner=?3", params![normalize_obj_id(id), ctx.now, tx.owner])?;
                }
                let (feed, admitted) = ctx.apply(&tx, &hits, Some(&rules))?;
                tx.commit()?;
                Ok((feed, written, admitted))
            })
            .await?;
        admitted += self.admit_feed_hits(feed).await?;
        if admitted > 0 {
            self.trim_reading_window().await?;
            self.bump(&["reading"]);
        }
        Ok(json!({ "written": written, "admitted": admitted }))
    }

    /// `relations.put`: `by` is the caller's DID.
    pub async fn relations_put(&self, relations: Vec<RelationInput>, by: &str) -> HsResult<Value> {
        if relations.len() > 500 {
            return Err(bad("homestation.scan.tooMany: at most 500 relations"));
        }
        let by = by.to_string();
        self.db
            .call(move |c| {
                let tx = c.transaction()?;
                let now = now_ms();
                let mut written = 0;
                for r in &relations {
                    if !RELATION_KINDS.contains(&r.kind.as_str()) {
                        return Err(bad(format!("homestation.scan.kind: {} is not one of {}", r.kind, RELATION_KINDS.join(", "))));
                    }
                    let (a, b) = (check_obj(&r.a)?, check_obj(&r.b)?);
                    if a == b {
                        continue;
                    }
                    put_relation(&tx, &a, &b, &r.kind, r.why.as_deref().map(|w| cut(w, 300)).as_deref(), &by, now)?;
                    written += 1;
                }
                tx.commit()?;
                Ok(json!({ "written": written }))
            })
            .await
    }

    /// `events.put`: new events get `e-…`; members are `in_event` relations; at most 500 events,
    /// the least recently updated go first.
    pub async fn events_put(&self, events: Vec<EventInput>, by: &str) -> HsResult<Value> {
        if events.len() > 50 {
            return Err(bad("homestation.scan.tooMany: at most 50 events"));
        }
        let by = by.to_string();
        self.db
            .call(move |c| {
                let tx = c.transaction()?;
                let now = now_ms();
                let mut out = Vec::new();
                for e in &events {
                    let title = cut(&e.title, 200);
                    if title.is_empty() {
                        return Err(bad("homestation.scan.eventTitle"));
                    }
                    let id = match e.id.as_deref().map(str::trim).filter(|i| !i.is_empty()) {
                        Some(id) if id.starts_with("e-") && id.len() <= 64 => id.to_string(),
                        Some(id) => return Err(bad(format!("homestation.scan.eventId: {id}"))),
                        None => new_id("e"),
                    };
                    tx.execute(
                        "INSERT INTO events(owner, id, title, summary, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
                         ON CONFLICT(owner, id) DO UPDATE SET title=excluded.title, summary=excluded.summary, updated_at=excluded.updated_at",
                        params![tx.owner, id, title, cut(&e.summary, 1000), now],
                    )?;
                    for m in e.members.iter().take(100) {
                        put_relation(&tx, &check_obj(&m.obj_id)?, &id, IN_EVENT, m.adds.as_deref().map(|a| cut(a, 300)).as_deref(), &by, now)?;
                    }
                    out.push(json!({ "id": id, "title": title }));
                }
                let mut stmt = tx.prepare("SELECT id FROM events WHERE owner=?1 ORDER BY updated_at DESC, id LIMIT -1 OFFSET ?2")?;
                let old = stmt.query_map(params![tx.owner, MAX_EVENTS], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                for id in old {
                    tx.execute("DELETE FROM events WHERE owner=?1 AND id=?2", params![tx.owner, id])?;
                    tx.execute("DELETE FROM relations WHERE owner=?1 AND b=?2 AND kind=?3", params![tx.owner, id, IN_EVENT])?;
                }
                tx.commit()?;
                Ok(json!({ "events": out }))
            })
            .await
    }

    pub async fn events(&self, since: i64, limit: usize) -> HsResult<Vec<EventRow>> {
        self.db.call(move |c| list_events(c, since, limit)).await
    }

    pub async fn relations(&self, obj_id: &str) -> HsResult<Vec<Relation>> {
        let id = normalize_obj_id(obj_id);
        self.db.call(move |c| relations_of(c, &id)).await
    }
}
