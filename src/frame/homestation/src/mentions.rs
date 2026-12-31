//! @-mentions (P10): a Feed Object names people in `mentions.dids`. The mentioned owner records
//! it (`settings` key `mention:<entry>`) and is notified once per entry; the object does not
//! join the reading list by being a mention.

use crate::audience::Reader;
use crate::db::{get_setting, set_setting};
use crate::error::HsResult;
use crate::protocol::*;
use crate::{now_ms, Station};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const MENTION_PREFIX: &str = "mention:";
const MAX_RECENT_PEOPLE: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MentionRecord {
    pub obj_id: String,
    pub at: i64,
    pub from: String,
}

fn mention_records(conn: &crate::db::Conn) -> HsResult<Vec<MentionRecord>> {
    let mut stmt = conn.prepare("SELECT value FROM settings WHERE owner=?1 AND key LIKE 'mention:%'")?;
    let rows = stmt.query_map(params![conn.owner], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows.iter().filter_map(|v| serde_json::from_str(v).ok()).collect())
}

impl Station {
    /// Records an arrived object (pushed or fetched) that mentions the owner. A later version of
    /// the same entry replaces the record without a second notification: an edit notifies only
    /// people it newly mentions.
    pub(crate) async fn note_mention(&self, obj_id: &str, feed: &FeedObject, already_notified: bool) -> HsResult<()> {
        if feed.publisher == self.cfg.owner || !feed.mentions_did(&self.cfg.owner) {
            return Ok(());
        }
        let key = format!("{MENTION_PREFIX}{}", feed.entry.clone().unwrap_or_else(|| obj_id.to_string()));
        let (obj_id_s, from, iat) = (obj_id.to_string(), feed.publisher.clone(), feed.iat);
        let now = now_ms();
        let changed = self
            .db
            .call(move |c| {
                let existing: Option<MentionRecord> = get_setting(c, &key)?.and_then(|v| serde_json::from_str(&v).ok());
                let (record, new) = match existing {
                    Some(r) if r.obj_id == obj_id_s => return Ok(None),
                    Some(r) if crate::objects::get_feed(c, &r.obj_id)?.is_some_and(|known| known.iat > iat) => return Ok(None),
                    Some(r) => (MentionRecord { obj_id: obj_id_s, ..r }, false),
                    None => (MentionRecord { obj_id: obj_id_s, at: now, from }, true),
                };
                set_setting(c, &key, &serde_json::to_string(&record)?)?;
                Ok(Some(new))
            })
            .await?;
        let Some(new) = changed else { return Ok(()) };
        self.bump(&["mentions"]);
        if new && !already_notified {
            let name = self.identity_names().await.get(&feed.publisher).cloned().unwrap_or_else(|| crate::projection::did_display_name(&feed.publisher));
            let text: String = feed.content.as_ref().and_then(|c| c.text.clone().or_else(|| c.title.clone())).unwrap_or_default().chars().take(120).collect();
            self.notify(&self.notice_text("mention", &[("name", &name)]).await, &text, &format!("mention:{}", normalize_obj_id(obj_id))).await;
        }
        Ok(())
    }

    /// `mentions.list`: newest first, paged by the last ObjId.
    pub async fn list_mentions(&self, cursor: Option<String>, limit: usize) -> HsResult<Value> {
        let mut records = self.db.call(|c| mention_records(c)).await?;
        records.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.obj_id.cmp(&b.obj_id)));
        let start = match &cursor {
            Some(cur) => records.iter().position(|r| &r.obj_id == cur).map(|i| i + 1).unwrap_or(records.len()),
            None => 0,
        };
        let slice: Vec<MentionRecord> = records.iter().skip(start).take(limit).cloned().collect();
        let next = if start + limit < records.len() && !slice.is_empty() { slice.last().map(|r| r.obj_id.clone()) } else { None };
        let cards = self.cards(slice.iter().map(|r| r.obj_id.clone()).collect(), Reader::Owner).await?;
        Ok(json!({ "items": slice, "nextCursor": next, "cards": cards }))
    }

    /// People the user interacted with lately (`ui.bootstrap.recentPeople`): whose posts they
    /// commented on, quoted, reposted or reacted to, whom they mentioned and who mentioned them.
    pub async fn recent_people(&self) -> HsResult<Vec<String>> {
        let owner = self.cfg.owner.clone();
        self.db
            .call(move |c| {
                let mut seen: Vec<(String, i64)> = Vec::new();
                let mut stmt = c.prepare(
                    "SELECT f.publisher, p.updated_at FROM published p JOIN feed_index f ON f.owner=p.owner AND f.obj_id=p.target
                     WHERE p.owner=?1 AND p.target IS NOT NULL ORDER BY p.updated_at DESC LIMIT 100",
                )?;
                seen.extend(stmt.query_map(params![c.owner], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<(String, i64)>, _>>()?);
                let mut stmt = c.prepare(
                    "SELECT h.current, p.created_at FROM published p JOIN heads h ON h.owner=p.owner AND h.entry=p.entry
                     WHERE p.owner=?1 AND p.kind IN ('post','comment','quote') AND h.current IS NOT NULL ORDER BY p.created_at DESC LIMIT 100",
                )?;
                let own = stmt.query_map(params![c.owner], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
                for (current, at) in own {
                    if let Some(mentions) = crate::objects::get_feed(c, &current)?.and_then(|f| f.mentions) {
                        seen.extend(mentions.dids.into_iter().map(|d| (d, at)));
                    }
                }
                seen.extend(mention_records(c)?.into_iter().map(|r| (r.from, r.at)));
                seen.sort_by_key(|(_, at)| std::cmp::Reverse(*at));
                let mut out: Vec<String> = Vec::new();
                for (did, _) in seen {
                    if did != owner && !out.contains(&did) {
                        out.push(did);
                    }
                    if out.len() == MAX_RECENT_PEOPLE {
                        break;
                    }
                }
                Ok(out)
            })
            .await
    }
}
