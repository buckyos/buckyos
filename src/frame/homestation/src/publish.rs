//! Publish Service (§4.3, §16): signs Feed Objects, serially issues the Heads of the owner's
//! entries, keeps the stream's change sequence and read grants, and records publish tasks.

use crate::audience::AudienceSpec;
use crate::db::Conn;
use crate::error::{bad, HsError, HsResult};
use crate::objects::{bucket_err, canonical, get_object, index_feed, put_object, StoredObject};
use crate::protocol::*;
use crate::sign::Signer;
use crate::{new_id, now_ms, now_s, Station};
use buckyos_api::bucket_client::{BucketId, ListRequest};
use buckyos_api::{HOMESTATION_BUCKET_ENTRIES, HOMESTATION_BUCKET_PUBLISHED, HOMESTATION_BUCKET_SCRATCH};
use ndn_lib::ObjId;
use rusqlite::{params, OptionalExtension};
use std::collections::BTreeMap;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Post,
    Comment,
    Repost,
    Quote,
    Like,
    Dislike,
    Bookmark,
    Follow,
}

impl EntryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Post => "post",
            Self::Comment => "comment",
            Self::Repost => "repost",
            Self::Quote => "quote",
            Self::Like => "like",
            Self::Dislike => "dislike",
            Self::Bookmark => "bookmark",
            Self::Follow => "follow",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "post" => Self::Post,
            "comment" => Self::Comment,
            "repost" => Self::Repost,
            "quote" => Self::Quote,
            "like" => Self::Like,
            "dislike" => Self::Dislike,
            "bookmark" => Self::Bookmark,
            "follow" => Self::Follow,
            _ => return None,
        })
    }
    pub fn of_comment(comment_type: FeedCommentType) -> Self {
        match comment_type {
            FeedCommentType::Text => Self::Comment,
            FeedCommentType::Like => Self::Like,
            FeedCommentType::Dislike => Self::Dislike,
            FeedCommentType::Bookmark => Self::Bookmark,
            FeedCommentType::Repost => Self::Repost,
            FeedCommentType::Quote => Self::Quote,
        }
    }
    pub fn is_reaction(self) -> bool {
        matches!(self, Self::Like | Self::Dislike | Self::Bookmark)
    }
}

#[derive(Debug, Clone)]
pub struct EntryRow {
    pub entry: String,
    pub key: String,
    pub namespace: String,
    pub kind: EntryKind,
    pub audience: AudienceSpec,
    pub category: Option<String>,
    pub target: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

fn entry_row(r: &rusqlite::Row) -> rusqlite::Result<EntryRow> {
    let audience: String = r.get(4)?;
    let kind: String = r.get(3)?;
    Ok(EntryRow {
        entry: r.get(0)?,
        key: r.get(1)?,
        namespace: r.get(2)?,
        kind: EntryKind::parse(&kind).unwrap_or(EntryKind::Post),
        audience: serde_json::from_str(&audience).unwrap_or(AudienceSpec::Public),
        category: r.get(5)?,
        target: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
    })
}

pub const ENTRY_COLUMNS: &str = "entry, key, namespace, kind, audience, category, target, created_at, updated_at";

pub fn get_entry(conn: &Conn, entry: &str) -> HsResult<Option<EntryRow>> {
    Ok(conn
        .query_row(&format!("SELECT {ENTRY_COLUMNS} FROM published WHERE entry=?1 AND owner=?2"), [entry, conn.owner], entry_row)
        .optional()?)
}

pub fn list_entries(conn: &Conn, order_by: &str) -> HsResult<Vec<EntryRow>> {
    let mut stmt = conn.prepare(&format!("SELECT {ENTRY_COLUMNS} FROM published WHERE owner=?1 {order_by}"))?;
    let rows = stmt.query_map([conn.owner], entry_row)?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

#[derive(Debug, Clone, PartialEq)]
pub struct HeadRow {
    pub entry: String,
    pub publisher: String,
    pub seq: u64,
    pub state: HeadState,
    pub current: Option<String>,
    pub head_obj_id: String,
    pub conflict_obj_id: Option<String>,
    pub restricted: bool,
    pub updated_at_ms: i64,
}

pub fn get_head(conn: &Conn, entry: &str) -> HsResult<Option<HeadRow>> {
    Ok(conn
        .query_row(
            "SELECT entry, publisher, seq, state, current, head_obj_id, conflict_obj_id, restricted, updated_at_ms FROM heads WHERE entry=?1 AND owner=?2",
            [entry, conn.owner],
            |r| {
                let state: String = r.get(3)?;
                Ok(HeadRow {
                    entry: r.get(0)?,
                    publisher: r.get(1)?,
                    seq: r.get::<_, i64>(2)? as u64,
                    state: HeadState::parse(&state).unwrap_or(HeadState::Active),
                    current: r.get(4)?,
                    head_obj_id: r.get(5)?,
                    conflict_obj_id: r.get(6)?,
                    restricted: r.get::<_, i64>(7)? != 0,
                    updated_at_ms: r.get(8)?,
                })
            },
        )
        .optional()?)
}

/// Known versions of an entry, oldest first.
pub fn entry_versions(conn: &Conn, entry: &str) -> HsResult<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT v.obj_id FROM entry_versions v LEFT JOIN feed_index f ON f.owner=v.owner AND f.obj_id=v.obj_id
         WHERE v.entry=?1 AND v.owner=?2 ORDER BY COALESCE(f.iat, 0), v.first_seen, v.rowid",
    )?;
    let rows = stmt.query_map([entry, conn.owner], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
    Ok(rows)
}

/// Settings key marking an own version the owner stopped providing to others (E4).
pub const HIDDEN_PREFIX: &str = "hidden:";

pub fn is_hidden(conn: &Conn, obj_id: &str) -> HsResult<bool> {
    Ok(crate::db::get_setting(conn, &format!("{HIDDEN_PREFIX}{}", normalize_obj_id(obj_id)))?.is_some())
}

/// Versions of an own entry others may still read, oldest first.
pub fn provided_versions(conn: &Conn, entry: &str) -> HsResult<Vec<String>> {
    let mut out = Vec::new();
    for version in entry_versions(conn, entry)? {
        if !is_hidden(conn, &version)? {
            out.push(version);
        }
    }
    Ok(out)
}

/// The read grants of an own entry from scratch: its Heads and the versions it still provides.
fn regrant_entry(conn: &Conn, entry: &str) -> HsResult<()> {
    conn.execute("DELETE FROM object_grants WHERE entry=?1 AND owner=?2", params![entry, conn.owner])?;
    conn.execute(
        "INSERT OR IGNORE INTO object_grants(owner, obj_id, entry) SELECT owner, head_obj_id, entry FROM head_history WHERE entry=?1 AND owner=?2",
        params![entry, conn.owner],
    )?;
    for version in provided_versions(conn, entry)? {
        grant(conn, &version, entry, 0)?;
    }
    Ok(())
}

fn feed_iat(conn: &Conn, obj_id: &str) -> HsResult<u64> {
    Ok(crate::objects::get_feed(conn, obj_id)?.map(|f| f.iat).unwrap_or(0))
}

pub fn add_version(conn: &Conn, entry: &str, obj_id: &str, now: i64) -> HsResult<()> {
    conn.execute(
        "INSERT OR IGNORE INTO entry_versions(owner, entry, obj_id, first_seen) VALUES (?4, ?1, ?2, ?3)",
        params![entry, obj_id, now, conn.owner],
    )?;
    Ok(())
}

/// Read grant: `obj_id` may be served to whoever may read `entry` (§4.5). FileObjects pass the
/// grant on to their content chunk, wrapped Feed Objects to their own parts.
pub fn grant(conn: &Conn, obj_id: &str, entry: &str, depth: u8) -> HsResult<()> {
    let obj_id = normalize_obj_id(obj_id);
    conn.execute("INSERT OR IGNORE INTO object_grants(owner, obj_id, entry) VALUES (?3, ?1, ?2)", params![obj_id, entry, conn.owner])?;
    if let Some(obj) = get_object(conn, &obj_id)? {
        if (matches!(obj.obj_type.as_str(), OBJ_TYPE_FILE | OBJ_TYPE_DIR | ndn_lib::OBJ_TYPE_CHUNK_LIST) || crate::objects::is_record_type(&obj.obj_type)) && depth < 128 {
            for child in crate::objects::object_dependencies(&obj_id, &crate::objects::canonical(&obj.body))? {
                grant(conn, &child, entry, depth + 1)?;
            }
        } else if obj.obj_type == OBJ_TYPE_FEED && depth < 2 {
            if let Ok(feed) = serde_json::from_value::<FeedObject>(obj.body.clone()) {
                for part in feed.content_parts() {
                    grant(conn, &part, entry, depth + 1)?;
                }
                if let Some(entry_of_inner) = &feed.entry {
                    if let Some(head) = get_head(conn, entry_of_inner)? {
                        conn.execute(
                            "INSERT OR IGNORE INTO object_grants(owner, obj_id, entry) VALUES (?3, ?1, ?2)",
                            params![head.head_obj_id, entry, conn.owner],
                        )?;
                    }
                }
            }
        }
    }
    Ok(())
}

pub fn append_change(conn: &Conn, entry: &str, kind: &str, seq: u64, now: i64) -> HsResult<i64> {
    conn.execute(
        "INSERT INTO stream_changes(owner, entry, kind, seq, at) VALUES (?5, ?1, ?2, ?3, ?4)",
        params![entry, kind, seq as i64, now, conn.owner],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn store_head_row(conn: &Conn, head: &FeedHead, head_obj_id: &str, restricted: bool, now: i64) -> HsResult<()> {
    conn.execute(
        "INSERT INTO heads(owner, entry, publisher, seq, state, current, head_obj_id, conflict_obj_id, restricted, updated_at_ms, verified_at)
         VALUES (?10, ?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9)
         ON CONFLICT(owner, entry) DO UPDATE SET publisher=excluded.publisher, seq=excluded.seq, state=excluded.state,
           current=excluded.current, head_obj_id=excluded.head_obj_id, conflict_obj_id=NULL,
           restricted=excluded.restricted, updated_at_ms=excluded.updated_at_ms, verified_at=excluded.verified_at",
        params![
            head.entry,
            head.publisher,
            head.seq as i64,
            head.state.as_str(),
            head.current,
            head_obj_id,
            restricted as i64,
            head.updated_at_ms as i64,
            now,
            conn.owner
        ],
    )?;
    Ok(())
}

/// Next Head of an owner entry: the seq is assigned under the database lock, so Heads of one
/// entry are strictly serial (§16.5).
fn write_own_head(
    conn: &Conn,
    signer: &Signer,
    owner: &str,
    entry: &str,
    state: HeadState,
    current: Option<&str>,
    restricted: bool,
    now: i64,
) -> HsResult<(String, u64)> {
    let last: Option<i64> = conn.query_row("SELECT MAX(seq) FROM head_history WHERE entry=?1 AND owner=?2", [entry, conn.owner], |r| r.get(0))?;
    let seq = last.unwrap_or(0) as u64 + 1;
    let head = FeedHead {
        kind: HEAD_KIND.into(),
        publisher: owner.to_string(),
        entry: entry.to_string(),
        seq,
        state,
        current: current.map(str::to_string),
        updated_at_ms: now as u64,
    };
    let claims = serde_json::to_value(&head)?;
    let jwt = signer.sign(&claims).map_err(HsError::Internal)?;
    let (head_obj_id, _) = obj_id_of(OBJ_TYPE_HEAD, &claims).map_err(HsError::Internal)?;
    put_object(
        conn,
        &StoredObject {
            obj_id: head_obj_id.clone(),
            obj_type: OBJ_TYPE_HEAD.into(),
            body: claims,
            jwt: Some(jwt),
            signer: Some(signer.signer_did.clone()),
            publisher: Some(owner.to_string()),
            verified: true,
            local_only: false,
        },
        Some("self"),
        now,
    )?;
    conn.execute(
        "INSERT INTO head_history(owner, entry, seq, head_obj_id, state, current, at) VALUES (?7, ?1, ?2, ?3, ?4, ?5, ?6)",
        params![entry, seq as i64, head_obj_id, state.as_str(), current, now, conn.owner],
    )?;
    store_head_row(conn, &head, &head_obj_id, restricted, now)?;
    conn.execute("INSERT OR IGNORE INTO object_grants(owner, obj_id, entry) VALUES (?3, ?1, ?2)", params![head_obj_id, entry, conn.owner])?;
    append_change(conn, entry, "head", seq, now)?;
    conn.execute("UPDATE published SET updated_at=?2 WHERE entry=?1 AND owner=?3", params![entry, now, conn.owner])?;
    Ok((head_obj_id, seq))
}

#[derive(Debug, Clone, Serialize)]
pub struct Published {
    pub entry: String,
    pub obj_id: Option<String>,
    pub head_obj_id: String,
    pub seq: u64,
    pub state: HeadState,
}

fn published_record(conn: &Conn, id: &str) -> HsResult<Option<Published>> {
    let found: Option<(String, String)> = conn.query_row(
        "SELECT f.entry, f.obj_id FROM feed_index f
         JOIN published p ON p.owner=f.owner AND p.entry=f.entry
         JOIN entry_versions v ON v.owner=f.owner AND v.entry=f.entry AND v.obj_id=f.obj_id
         WHERE f.owner=?1 AND f.wraps=?2 AND p.kind='post' AND f.kind='post'
         ORDER BY v.first_seen, v.rowid LIMIT 1",
        params![conn.owner, id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional()?;
    let Some((entry, id)) = found else { return Ok(None) };
    let head = get_head(conn, &entry)?.ok_or_else(|| HsError::Internal("published record without head".into()))?;
    Ok(Some(Published { entry, obj_id: Some(id), head_obj_id: head.head_obj_id, seq: head.seq, state: head.state }))
}

pub struct NewVersion {
    pub entry: String,
    pub kind: EntryKind,
    /// Required when the entry does not exist yet; kept otherwise.
    pub audience: Option<AudienceSpec>,
    pub target: Option<String>,
    pub category: Option<String>,
    pub obj_type: &'static str,
    pub claims: Value,
}

impl Station {
    pub fn own_entry(&self, namespace: EntryNamespace, key: &str) -> String {
        self.home().entry(namespace, key)
    }

    pub fn sign_object(&self, obj_type: &'static str, claims: &Value) -> HsResult<StoredObject> {
        if obj_type == OBJ_TYPE_FEED {
            let feed: FeedObject = serde_json::from_value(claims.clone()).map_err(|e| bad(format!("invalid feed object: {e}")))?;
            validate_feed_object(&feed).map_err(bad)?;
        }
        let (obj_id, _) = obj_id_of(obj_type, claims).map_err(bad)?;
        let jwt = self.signer.sign(claims).map_err(HsError::Internal)?;
        Ok(StoredObject {
            obj_id,
            obj_type: obj_type.into(),
            body: claims.clone(),
            jwt: Some(jwt),
            signer: Some(self.signer.signer_did.clone()),
            publisher: Some(self.cfg.owner.clone()),
            verified: true,
            local_only: false,
        })
    }

    /// Create the entry with its first Head, or publish a new version on it (§16.4 编辑).
    pub async fn publish_version(&self, version: NewVersion) -> HsResult<Published> {
        self.publish_version_with_record(version, None).await.map(|(result, _)| result)
    }

    async fn publish_version_with_record(&self, version: NewVersion, record: Option<StoredObject>) -> HsResult<(Published, bool)> {
        let obj = self.sign_object(version.obj_type, &version.claims)?;
        let entry = version.entry.clone();
        let key = self.entry_key(&entry)?;
        let signer = self.signer.clone();
        let owner = self.cfg.owner.clone();
        // Bound before anyone can see the version (bucket design §15.1); a failure below is
        // undone by settling the entry's bindings against what was committed.
        if let Err(e) = self.bind_version(&entry, &obj).await {
            self.settle_bindings(&entry).await;
            return Err(e);
        }
        let now = now_ms();
        let result = self
            .db
            .call(move |conn| {
                let tx = conn.transaction()?;
                if let Some(record) = &record {
                    if let Some(previous) = published_record(&tx, &record.obj_id)? {
                        return Ok((previous, false));
                    }
                    put_object(&tx, record, Some("self"), now)?;
                }
                let existing = get_entry(&tx, &version.entry)?;
                let audience = match (&existing, version.audience) {
                    (Some(row), _) => row.audience.clone(),
                    (None, Some(audience)) => audience,
                    (None, None) => return Err(bad("a new entry needs an audience")),
                };
                if existing.is_none() {
                    tx.execute(
                        "INSERT INTO published(owner, entry, key, namespace, kind, audience, category, target, created_at, updated_at)
                         VALUES (?9, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
                        params![
                            version.entry,
                            key.1,
                            key.0.as_str(),
                            version.kind.as_str(),
                            serde_json::to_string(&audience)?,
                            version.category,
                            version.target,
                            now,
                            tx.owner
                        ],
                    )?;
                }
                put_object(&tx, &obj, Some("self"), now)?;
                if obj.obj_type == OBJ_TYPE_FEED {
                    let feed: FeedObject = serde_json::from_value(obj.body.clone())?;
                    index_feed(&tx, &obj.obj_id, &feed, true)?;
                }
                add_version(&tx, &version.entry, &obj.obj_id, now)?;
                grant(&tx, &obj.obj_id, &version.entry, 0)?;
                let restricted = !audience.is_public();
                let (head_obj_id, seq) =
                    write_own_head(&tx, &signer, &owner, &version.entry, HeadState::Active, Some(&obj.obj_id), restricted, now)?;
                tx.commit()?;
                Ok((Published { entry: version.entry, obj_id: Some(obj.obj_id), head_obj_id, seq, state: HeadState::Active }, true))
            })
            .await;
        let result = match result {
            Ok((result, true)) => result,
            Ok((result, false)) => {
                self.settle_bindings(&entry).await;
                return Ok((result, false));
            }
            Err(e) => {
                self.settle_bindings(&entry).await;
                return Err(e);
            }
        };
        self.settle_public(&result.entry).await;
        self.bump(&["published", "profile"]);
        self.zone_touch(&result.entry, "head").await;
        Ok((result, true))
    }

    /// A new Head on an existing owner entry: withdraw it, or point it at a known version
    /// again (E16 再次点赞).
    pub async fn set_entry_state(&self, entry: &str, state: HeadState, current: Option<String>) -> HsResult<Published> {
        let signer = self.signer.clone();
        let owner = self.cfg.owner.clone();
        let entry = entry.to_string();
        let now = now_ms();
        let result = self
            .db
            .call(move |conn| {
                let tx = conn.transaction()?;
                let row = get_entry(&tx, &entry)?.ok_or_else(|| HsError::NotFound("no such entry".into()))?;
                if let Some(current) = &current {
                    if !entry_versions(&tx, &entry)?.contains(current) {
                        return Err(bad("the Head may only point at a version of this entry"));
                    }
                }
                let (head_obj_id, seq) = write_own_head(&tx, &signer, &owner, &entry, state, current.as_deref(), !row.audience.is_public(), now)?;
                tx.commit()?;
                Ok(Published { entry, obj_id: current, head_obj_id, seq, state })
            })
            .await?;
        // A withdrawn entry stops holding its versions and files; withdrawing again retries.
        self.settle_bindings(&result.entry).await;
        self.settle_public(&result.entry).await;
        self.bump(&["published", "profile", "comments", "saved"]);
        self.zone_touch(&result.entry, "head").await;
        Ok(result)
    }

    /// Audience is an entry policy: changing it issues no Head, only a stream change (§4.5).
    pub async fn set_audience(&self, entry: &str, audience: AudienceSpec) -> HsResult<()> {
        audience.validate().map_err(bad)?;
        let entry = entry.to_string();
        let entry2 = entry.clone();
        let now = now_ms();
        let audience2 = audience.clone();
        let (seq, versions, narrowed) = self
            .db
            .call(move |conn| {
                let tx = conn.transaction()?;
                let row = get_entry(&tx, &entry2)?.ok_or_else(|| HsError::NotFound("no such entry".into()))?;
                if row.kind.is_reaction() || row.kind == EntryKind::Follow || row.kind == EntryKind::Repost {
                    return Err(bad("the audience of interactions follows their target"));
                }
                let narrowed = row.audience.is_public() && !audience2.is_public();
                tx.execute(
                    "UPDATE published SET audience=?2, updated_at=?3 WHERE entry=?1 AND owner=?4",
                    params![entry2, serde_json::to_string(&audience2)?, now, tx.owner],
                )?;
                tx.execute("UPDATE heads SET restricted=?2 WHERE entry=?1 AND owner=?3", params![entry2, (!audience2.is_public()) as i64, tx.owner])?;
                let head = get_head(&tx, &entry2)?.ok_or_else(|| HsError::Internal("entry without head".into()))?;
                append_change(&tx, &entry2, "audience", head.seq, now)?;
                let versions = entry_versions(&tx, &entry2)?;
                tx.commit()?;
                Ok((head, versions, narrowed))
            })
            .await?;
        self.settle_public(&entry).await;
        self.bump(&["published", "profile"]);
        self.zone_touch(&entry, "audience").await;
        if narrowed {
            let files = self.entry_files(&entry, true).await?;
            if let Err(e) = self.revoke_media_tokens(&files).await {
                log::warn!("media tokens of {entry} not revoked: {e}");
            }
        }
        if seq.state == HeadState::Active {
            let recipients = self.audience_recipients(&audience).await;
            let mut objects = versions.last().cloned().into_iter().collect::<Vec<_>>();
            objects.push(seq.head_obj_id.clone());
            self.enqueue_delivery(Some(&entry), &objects, &recipients, None, !audience.is_public()).await?;
        }
        Ok(())
    }

    /// Who may currently read an entry with this audience and is known to us (Push targets).
    /// Without Message Center no relation-based push goes out; readers still pull with a
    /// fresh check.
    pub async fn audience_recipients(&self, audience: &AudienceSpec) -> Vec<String> {
        let contacts = self.contacts.current_list().await.unwrap_or_default();
        let followers = self.active_followers().await.unwrap_or_default();
        let friends: Vec<String> = contacts.iter().filter(|c| c.friend && !c.blocked).map(|c| c.did.clone()).collect();
        let mut out: Vec<String> = match audience {
            AudienceSpec::Public | AudienceSpec::Followers => followers.into_iter().chain(friends).collect(),
            AudienceSpec::Friends => friends,
            AudienceSpec::Group { group_id } => {
                let mut members = Vec::new();
                for c in contacts.iter().filter(|c| !c.blocked && c.tags.iter().any(|g| g == group_id)) {
                    if self.contacts.member_now(&c.did, group_id).await.unwrap_or(false) {
                        members.push(c.did.clone());
                    }
                }
                members
            }
            AudienceSpec::Dids { dids } => dids.clone(),
        };
        out.retain(|d| d != &self.cfg.owner);
        out.sort();
        out.dedup();
        out
    }

    pub async fn active_followers(&self) -> HsResult<Vec<String>> {
        self.db
            .call(|c| {
                let mut stmt = c.prepare("SELECT did FROM followers WHERE state='active' AND owner=?1")?;
                let rows = stmt.query_map([c.owner], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
                Ok(rows)
            })
            .await
    }

    pub async fn collector_dids(&self) -> Vec<String> {
        self.settings().await.map(|s| s.collectors.into_iter().map(|c| c.did).collect()).unwrap_or_default()
    }

    /// Everyone who received an object of this entry before: edits and withdrawals follow the
    /// known propagation paths (§13.5).
    pub async fn previous_recipients(&self, entry: &str) -> HsResult<Vec<String>> {
        let entry = entry.to_string();
        self.db
            .call(move |c| {
                let mut stmt = c.prepare("SELECT DISTINCT recipient FROM outbox WHERE entry=?1 AND owner=?2")?;
                let rows = stmt.query_map(params![entry, c.owner], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
                Ok(rows)
            })
            .await
    }

    pub async fn withdraw(&self, entry: &str) -> HsResult<Option<Published>> {
        let entry_s = entry.to_string();
        let head = self.db.call(move |c| get_head(c, &entry_s)).await?;
        let Some(head) = head else { return Err(HsError::NotFound("no such entry".into())) };
        if head.publisher != self.cfg.owner {
            return Err(HsError::Forbidden("only the entry controller can withdraw it (§16.4)".into()));
        }
        if head.state == HeadState::Withdrawn {
            self.settle_bindings(entry).await;
            self.settle_public(entry).await;
            return Ok(None);
        }
        let published = self.set_entry_state(entry, HeadState::Withdrawn, None).await?;
        let mut recipients = self.previous_recipients(entry).await?;
        let entry_s = entry.to_string();
        let row = self.db.call(move |c| get_entry(c, &entry_s)).await?;
        if let Some(row) = &row {
            recipients.extend(self.audience_recipients(&row.audience).await);
            if row.audience.is_public() {
                recipients.extend(self.collector_dids().await);
            }
        }
        recipients.sort();
        recipients.dedup();
        let restricted = row.is_some_and(|r| !r.audience.is_public());
        self.enqueue_delivery(Some(entry), std::slice::from_ref(&published.head_obj_id), &recipients, None, restricted).await?;
        self.after_own_state_change(entry).await?;
        Ok(Some(published))
    }

    /// Edit the text of a post, comment or quote: a new version declaring the same entry,
    /// `base_on` the previous one (E14).
    pub async fn edit(&self, entry: &str, text: &str) -> HsResult<Published> {
        let text = text.trim().to_string();
        if text.is_empty() || text.chars().count() > 2000 {
            return Err(bad("text must be 1–2000 characters"));
        }
        let entry_s = entry.to_string();
        let (row, head) = self.db.call(move |c| Ok((get_entry(c, &entry_s)?, get_head(c, &entry_s)?))).await?;
        let row = row.ok_or_else(|| HsError::NotFound("no such entry".into()))?;
        let head = head.ok_or_else(|| HsError::NotFound("no such entry".into()))?;
        if head.state == HeadState::Withdrawn {
            return Err(HsError::Conflict("a withdrawn entry cannot be edited".into()));
        }
        if !matches!(row.kind, EntryKind::Post | EntryKind::Comment | EntryKind::Quote) {
            return Err(bad("only posts, comments and quotes have text to edit"));
        }
        let current = head.current.clone().ok_or_else(|| HsError::Internal("active head without version".into()))?;
        let current2 = current.clone();
        let previous = self
            .db
            .call(move |c| crate::objects::get_feed(c, &current2))
            .await?
            .ok_or_else(|| HsError::Internal("current version missing".into()))?;
        let mut next = previous.clone();
        next.iat = now_s();
        next.nonce = Some(new_id("n"));
        next.base_on = Some(current);
        match next.content.as_mut() {
            Some(content) => content.text = Some(text),
            None => next.content = Some(FeedContent::new(FeedContentType::Text, Some(text))),
        }
        let published = self
            .publish_version(NewVersion {
                entry: entry.to_string(),
                kind: row.kind,
                audience: None,
                target: row.target.clone(),
                category: row.category.clone(),
                obj_type: OBJ_TYPE_FEED,
                claims: next.to_value(),
            })
            .await?;
        let mut recipients = self.previous_recipients(entry).await?;
        recipients.extend(self.audience_recipients(&row.audience).await);
        recipients.sort();
        recipients.dedup();
        let objects = vec![published.obj_id.clone().unwrap(), published.head_obj_id.clone()];
        self.enqueue_delivery(Some(entry), &objects, &recipients, None, !row.audience.is_public()).await?;
        self.bump(&["comments", "reading"]);
        Ok(published)
    }

    /// A new version of an own post with all of its content (E2, E3). The entry, its kind and
    /// category stay; `public_history: false` writes no `base_on` and stops providing the
    /// replaced version to anyone but the owner (E4).
    pub async fn edit_post(&self, entry: &str, mut input: ContentInput, public_history: bool) -> HsResult<Published> {
        input.validate()?;
        let entry_s = entry.to_string();
        let (row, head) = self.db.call(move |c| Ok((get_entry(c, &entry_s)?, get_head(c, &entry_s)?))).await?;
        let row = row.ok_or_else(|| HsError::NotFound("no such entry".into()))?;
        let head = head.ok_or_else(|| HsError::NotFound("no such entry".into()))?;
        if head.state == HeadState::Withdrawn {
            return Err(HsError::Conflict("a withdrawn entry cannot be edited".into()));
        }
        if row.kind != EntryKind::Post {
            return Err(bad("only posts are edited with a full input; comments and quotes take a text"));
        }
        let current = head.current.clone().ok_or_else(|| HsError::Internal("active head without version".into()))?;
        input.category = row.category.clone();
        let mut obj = self.build_post(&input, entry, public_history.then(|| current.clone())).await?;
        let lookup = current.clone();
        obj.source = self.db.call(move |c| Ok(crate::objects::get_feed(c, &lookup)?.and_then(|f| f.source))).await?;
        let mentioned = obj.mentions.clone().map(|m| m.dids).unwrap_or_default();
        let published = self
            .publish_version(NewVersion {
                entry: entry.to_string(),
                kind: row.kind,
                audience: None,
                target: None,
                category: row.category.clone(),
                obj_type: OBJ_TYPE_FEED,
                claims: obj.to_value(),
            })
            .await?;
        if !public_history {
            self.hide_version(entry, &current).await?;
        }
        let mut recipients = self.previous_recipients(entry).await?;
        recipients.extend(self.audience_recipients(&row.audience).await);
        if row.audience.is_public() {
            recipients.extend(self.collector_dids().await);
        }
        recipients.extend(self.mention_recipients(&row.audience, &mentioned).await?);
        recipients.sort();
        recipients.dedup();
        let objects = vec![published.obj_id.clone().unwrap(), published.head_obj_id.clone()];
        self.enqueue_delivery(Some(entry), &objects, &recipients, None, !row.audience.is_public()).await?;
        self.bump(&["comments", "reading"]);
        Ok(published)
    }

    /// The replaced version is no longer provided to others (E4): its grants go, the files only
    /// it used lose their bindings, public provision and read tokens. The owner still reads it.
    async fn hide_version(&self, entry: &str, version: &str) -> HsResult<()> {
        let (entry_s, version_s) = (entry.to_string(), version.to_string());
        self.db
            .call(move |c| {
                let tx = c.transaction()?;
                crate::db::set_setting(&tx, &format!("{HIDDEN_PREFIX}{version_s}"), &entry_s)?;
                regrant_entry(&tx, &entry_s)?;
                tx.execute("DELETE FROM outbox WHERE obj_id=?1 AND state='pending' AND owner=?2", params![version_s, tx.owner])?;
                tx.commit()
            })
            .await?;
        let visible: std::collections::HashSet<String> = self.entry_files(entry, false).await?.into_iter().collect();
        let hidden_only: Vec<String> = self.entry_files(entry, true).await?.into_iter().filter(|f| !visible.contains(f)).collect();
        if let Err(e) = self.revoke_media_tokens(&hidden_only).await {
            log::warn!("media tokens of a hidden version of {entry} not revoked: {e}");
        }
        self.settle_bindings(entry).await;
        self.settle_public(entry).await;
        self.bump(&["published"]);
        Ok(())
    }

    /// `item.versions`: the versions of the entry `obj_id` belongs to as this reader knows them,
    /// oldest first (E4). The owner sees every version, hidden ones marked; another reader
    /// sees what it holds plus the earlier versions the author still provides along
    /// `base_on` (fetched to be listed, not kept).
    pub async fn list_versions(&self, obj_id: &str) -> HsResult<Vec<Value>> {
        const MAX_WALK: usize = 32;
        let id = normalize_obj_id(obj_id);
        let id2 = id.clone();
        let (feed, own, current, known) = self
            .db
            .call(move |c| {
                let Some(feed) = crate::objects::get_feed(c, &id2)? else { return Ok((None, false, None, vec![])) };
                let entry = feed.entry.clone().unwrap_or_default();
                let own = get_entry(c, &entry)?.is_some();
                if !own && !crate::objects::entry_valid(c, &id2)? {
                    let iat = feed.iat;
                    return Ok((Some(feed), false, Some(id2.clone()), vec![(id2, iat, false)]));
                }
                let current = get_head(c, &entry)?.and_then(|h| h.current);
                let mut known = Vec::new();
                for version in entry_versions(c, &entry)? {
                    if crate::objects::has_object(c, &version)? {
                        known.push((version.clone(), feed_iat(c, &version)?, own && is_hidden(c, &version)?));
                    }
                }
                Ok((Some(feed), own, current, known))
            })
            .await?;
        let Some(feed) = feed else { return Err(HsError::NotFound("no such object".into())) };
        let known: Vec<(String, u64, bool, bool)> = known.into_iter().map(|(v, iat, hidden)| (v, iat, true, hidden)).collect();
        let mut provided: Vec<(String, u64, bool, bool)> = Vec::new();
        if !own {
            let mut next = known.iter().max_by_key(|v| v.1).map(|v| v.0.clone());
            let mut walked = 0;
            while let Some(version) = next.take() {
                if walked == MAX_WALK || provided.iter().any(|v| v.0 == version) {
                    break;
                }
                walked += 1;
                let base = match known.iter().find(|v| v.0 == version) {
                    Some(_) => {
                        let lookup = version.clone();
                        self.db.call(move |c| Ok(crate::objects::get_feed(c, &lookup)?.and_then(|f| f.base_on))).await?
                    }
                    None => match self.peek_version(&feed.publisher, feed.entry.as_deref(), &version).await {
                        Some(found) => {
                            provided.push((version.clone(), found.iat, false, false));
                            found.base_on
                        }
                        None => None,
                    },
                };
                next = base.map(|b| normalize_obj_id(&b));
            }
        }
        // Held versions keep their known order; an earlier one found along `base_on` goes before
        // those of the same second.
        let mut versions: Vec<(String, u64, bool, bool)> = provided.into_iter().rev().chain(known).collect();
        versions.sort_by_key(|v| v.1);
        Ok(versions
            .into_iter()
            .enumerate()
            .map(|(n, (version, iat, held, hidden))| {
                let mut v = json!({ "objId": version, "version": n + 1, "iat": iat * 1000, "held": held, "current": current.as_deref() == Some(version.as_str()) });
                if hidden {
                    v["hidden"] = json!(true);
                }
                v
            })
            .collect())
    }

    /// An earlier version the author provides, read without keeping it.
    async fn peek_version(&self, publisher: &str, entry: Option<&str>, version: &str) -> Option<FeedObject> {
        let (home, origin) = self.origin_for_did(publisher).await.ok()?;
        let response = self.remote_get(&home.zone, &origin, &home.path(&format!("objects/{version}"))).await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        let body = response.text().await.ok()?;
        let verified = crate::objects::verify_jwt(self.directory.as_ref(), body.trim(), Some(OBJ_TYPE_FEED)).await.ok()?;
        let feed: FeedObject = serde_json::from_value(verified.claims).ok()?;
        (verified.obj_id == version && feed.publisher == publisher && feed.entry.as_deref() == entry).then_some(feed)
    }

    /// Bookkeeping after one of the owner's own entries changed state (personal state of
    /// interactions, author list of comments).
    pub async fn after_own_state_change(&self, entry: &str) -> HsResult<()> {
        let entry = entry.to_string();
        self.db
            .call(move |c| {
                let Some(row) = get_entry(c, &entry)? else { return Ok(()) };
                let Some(head) = get_head(c, &entry)? else { return Ok(()) };
                if head.state == HeadState::Withdrawn && row.kind == EntryKind::Bookmark {
                    if let Some(target) = &row.target {
                        c.execute(
                            "UPDATE personal SET bookmark_entry=NULL WHERE obj_id=?1 AND bookmark_entry=?2 AND owner=?3",
                            params![target, entry, c.owner],
                        )?;
                    }
                }
                Ok(())
            })
            .await?;
        self.bump(&["saved", "comments"]);
        Ok(())
    }
}

/* ── publish tasks (§9.7): idempotent per intent key ── */

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attachment {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub status: String,
    #[serde(default)]
    pub object: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkCard {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub cover: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArticleImage {
    pub name: String,
    pub object: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArticleInput {
    pub title: String,
    #[serde(default)]
    pub summary: String,
    pub markdown: String,
    /// Pictures of the body, referenced from the Markdown as `images/<name>` (P1).
    #[serde(default)]
    pub images: Vec<ArticleImage>,
}

pub const MAX_ARTICLE_CHARS: usize = 200_000;
pub const MAX_ARTICLE_IMAGES: usize = 64;
pub const MAX_TEXT_CHARS: usize = 2000;

/// What a post carries (E2): the publish input without its audience and zone-feed listing;
/// also the input of an edit.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentInput {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub link: Option<LinkCard>,
    #[serde(default)]
    pub article: Option<ArticleInput>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// A chosen or generated cover (`cyfile` image), fixed into `content.cover`.
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub mentions: Vec<String>,
    #[serde(default)]
    pub user_status: Option<FeedUserStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishInput {
    #[serde(flatten)]
    pub content: ContentInput,
    pub audience: AudienceSpec,
    /// Also list the post in the zone feed (§4.6); public posts only.
    #[serde(default)]
    pub zone_feed: bool,
}

/// A status worth carrying: a preset or a non-empty text.
pub fn user_status_of(status: &Option<FeedUserStatus>) -> Option<FeedUserStatus> {
    let status = status.as_ref()?;
    let text = status.text.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
    let preset = status.preset.clone().filter(|p| !p.is_empty());
    (text.is_some() || preset.is_some()).then_some(FeedUserStatus { preset, text })
}

/// Distinct mentioned DIDs in their order; none is `None`.
pub fn mentions_of(dids: &[String]) -> Option<FeedMentions> {
    let mut out: Vec<String> = Vec::new();
    for did in dids.iter().map(|d| d.trim()).filter(|d| !d.is_empty()) {
        if !out.iter().any(|d| d == did) {
            out.push(did.to_string());
        }
    }
    (!out.is_empty()).then_some(FeedMentions { dids: out })
}

pub fn validate_mention_input(dids: &[String]) -> HsResult<()> {
    let dids = mentions_of(dids).map(|m| m.dids).unwrap_or_default();
    validate_feed_mentions(&dids).map_err(|_| bad("homestation.validation.mentions"))
}

pub fn validate_tag_input(tags: &[String]) -> HsResult<()> {
    if tags.iter().any(|t| feed_tag_value(t).trim().is_empty() || t.chars().count() > FEED_MAX_TAG_CHARS) {
        return Err(bad("homestation.validation.tag"));
    }
    for (dimension, limit) in FEED_TAG_LIMITS {
        if tags.iter().filter(|t| feed_tag_dimension(t) == dimension).count() > limit {
            return Err(bad(format!("homestation.validation.tooMany.{dimension}")));
        }
    }
    Ok(())
}

impl ArticleInput {
    pub fn validate(&self) -> HsResult<()> {
        let title = self.title.trim().chars().count();
        if title == 0 || title > 120 || self.summary.chars().count() > 280 {
            return Err(bad("homestation.validation.articleTitle"));
        }
        if self.markdown.chars().count() > MAX_ARTICLE_CHARS {
            return Err(bad("homestation.validation.articleTooLong"));
        }
        if self.images.len() > MAX_ARTICLE_IMAGES {
            return Err(bad("homestation.validation.tooManyAttachments"));
        }
        let mut names = std::collections::HashSet::new();
        for image in &self.images {
            if !valid_image_name(&image.name) || !names.insert(image.name.as_str()) {
                return Err(bad("homestation.validation.articleImage"));
            }
        }
        Ok(())
    }
}

/// A file name inside the article's `images/` folder.
pub fn valid_image_name(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= 120 && name != "." && name != ".." && !name.chars().any(|c| c == '/' || c == '\\' || c.is_control())
}

impl ContentInput {
    pub fn validate(&self) -> HsResult<()> {
        if self.text.trim().chars().count() > MAX_TEXT_CHARS {
            return Err(bad("homestation.validation.textTooLong"));
        }
        if self.attachments.len() > FEED_MAX_MEDIA_PARTS {
            return Err(bad("homestation.validation.tooManyAttachments"));
        }
        if self.text.trim().is_empty() && self.attachments.is_empty() && self.link.is_none() && self.article.is_none() {
            return Err(bad("homestation.validation.empty"));
        }
        if self.attachments.iter().any(|a| a.status != "uploaded" || a.object.is_none()) {
            return Err(bad("homestation.validation.uploadPending"));
        }
        if self.attachments.iter().any(|a| !matches!(a.kind.as_str(), "image" | "video" | "audio" | "file" | "dir")) {
            return Err(bad("unsupported attachment kind"));
        }
        let count = |kind: &str| self.attachments.iter().filter(|a| a.kind == kind).count();
        if count("video") > 1 || count("audio") > 1 {
            return Err(bad("homestation.validation.oneVideoOrAudio"));
        }
        if let Some(link) = &self.link {
            if !is_http_url(&link.url) || link.title.trim().is_empty() || link.title.chars().count() > 120 || link.summary.chars().count() > 280 {
                return Err(bad("homestation.validation.url"));
            }
        }
        if let Some(article) = &self.article {
            article.validate()?;
        }
        if let Some(category) = &self.category {
            if category != "work" && category != "product" {
                return Err(bad("category is work or product"));
            }
        }
        validate_tag_input(&self.tags)?;
        validate_mention_input(&self.mentions)?;
        if let Some(status) = user_status_of(&self.user_status) {
            validate_feed_user_status(&status).map_err(|_| bad("homestation.validation.statusTooLong"))?;
        }
        Ok(())
    }

    /// Every object the input references: attachments, article pictures, the cover and the link's cover.
    pub fn objects(&self) -> Vec<String> {
        let mut out: Vec<String> = self.attachments.iter().filter_map(|a| a.object.clone()).collect();
        if let Some(article) = &self.article {
            out.extend(article.images.iter().map(|i| i.object.clone()));
        }
        out.extend(self.cover.clone());
        out.extend(self.link.as_ref().and_then(|l| l.cover.clone()));
        let mut seen = std::collections::HashSet::new();
        out.into_iter().map(|id| normalize_obj_id(&id)).filter(|id| seen.insert(id.clone())).collect()
    }
}

impl PublishInput {
    pub fn validate(&self) -> HsResult<()> {
        self.audience.validate().map_err(bad)?;
        if self.zone_feed && !self.audience.is_public() {
            return Err(bad("homestation.validation.zoneFeedPublic"));
        }
        self.content.validate()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishTaskRow {
    pub key: String,
    pub stage: String,
    pub entry: Option<String>,
    pub obj_id: Option<String>,
    pub error: Option<String>,
    pub created_at: i64,
    /// A scheduled draft's planned time (P5), kept in the task's stored input.
    pub scheduled_at: Option<i64>,
    pub delayed: bool,
}

pub fn get_task(conn: &Conn, key: &str) -> HsResult<Option<(PublishTaskRow, String)>> {
    Ok(conn
        .query_row(
            "SELECT key, stage, entry, obj_id, error, created_at, input FROM publish_tasks WHERE key=?1 AND owner=?2",
            [key, conn.owner],
            |r| {
                let input: String = r.get(6)?;
                let schedule = serde_json::from_str::<Value>(&input).ok().and_then(|v| v.get("schedule").cloned());
                Ok((
                    PublishTaskRow {
                        key: r.get(0)?,
                        stage: r.get(1)?,
                        entry: r.get(2)?,
                        obj_id: r.get(3)?,
                        error: r.get(4)?,
                        created_at: r.get(5)?,
                        scheduled_at: schedule.as_ref().and_then(|s| s.get("scheduledAt")).and_then(Value::as_i64),
                        delayed: schedule.as_ref().and_then(|s| s.get("delayed")).and_then(Value::as_bool).unwrap_or(false),
                    },
                    input,
                ))
            },
        )
        .optional()?)
}

fn set_task(conn: &Conn, key: &str, stage: &str, entry: Option<&str>, obj_id: Option<&str>, error: Option<&str>, now: i64) -> HsResult<()> {
    conn.execute(
        "UPDATE publish_tasks SET stage=?2, entry=?3, obj_id=?4, error=?5, updated_at=?6 WHERE key=?1 AND owner=?7",
        params![key, stage, entry, obj_id, error, now, conn.owner],
    )?;
    Ok(())
}

#[derive(Debug, Clone)]
pub enum TaskSource {
    Input(PublishInput),
    Share(ShareInput),
}

/// A quote-forward of a private capture (K11): the user's words, the audience, and whether the
/// card carries the full text.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareInput {
    #[serde(rename = "share")]
    pub capture: String,
    pub text: String,
    #[serde(default)]
    pub full: bool,
    pub audience: AudienceSpec,
}

/// Longest card summary of a quote-forward.
pub const SHARE_SUMMARY_CHARS: usize = 200;

/// `publish.share_target`: `reason` when the full text may not go along — `no_full_text`
/// (the capture wraps nothing), `unavailable` (not held here), `disabled` (setting off),
/// `quota` (not enough space left in `published`).
#[derive(Debug, Clone, Serialize)]
pub struct ShareTarget {
    pub full_allowed: bool,
    pub full_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// When a scheduled draft is published (P5): its planned time and whether it went out late.
#[derive(Debug, Clone, Copy)]
pub struct Schedule {
    pub scheduled_at: i64,
    pub delayed: bool,
}

impl Station {
    /// Publish a new post for an intent key; the same key never produces a second post (A41).
    pub async fn publish(&self, key: &str, input: PublishInput) -> HsResult<PublishTaskRow> {
        self.check_publish_input(&input).await?;
        self.run_task(key, TaskSource::Input(input), None).await
    }

    pub async fn check_publish_input(&self, input: &PublishInput) -> HsResult<()> {
        input.validate()?;
        if input.zone_feed {
            self.check_zone_writer().await?;
        }
        Ok(())
    }

    pub async fn retry_publish(&self, key: &str) -> HsResult<PublishTaskRow> {
        let key_s = key.to_string();
        let task = self.db.call(move |c| get_task(c, &key_s)).await?;
        let (row, input) = task.ok_or_else(|| HsError::NotFound("unknown_task".into()))?;
        if row.stage == "published" {
            return Ok(row);
        }
        let source: Value = serde_json::from_str(&input)?;
        let source = match source.get("share") {
            Some(_) => TaskSource::Share(serde_json::from_value(source)?),
            None => TaskSource::Input(serde_json::from_value(source)?),
        };
        let schedule = row.scheduled_at.map(|scheduled_at| Schedule { scheduled_at, delayed: row.delayed });
        self.run_task(key, source, schedule).await
    }

    pub(crate) async fn run_task(&self, key: &str, source: TaskSource, schedule: Option<Schedule>) -> HsResult<PublishTaskRow> {
        if key.is_empty() || key.len() > 128 {
            return Err(bad("invalid publish key"));
        }
        let mut stored_input = match &source {
            TaskSource::Input(input) => serde_json::to_value(input)?,
            TaskSource::Share(share) => serde_json::to_value(share)?,
        };
        if let Some(schedule) = schedule {
            stored_input["schedule"] = json!({ "scheduledAt": schedule.scheduled_at, "delayed": schedule.delayed });
        }
        let stored_input = stored_input.to_string();
        let key_s = key.to_string();
        let now = now_ms();
        let existing = self
            .db
            .call(move |c| {
                if let Some((row, _)) = get_task(c, &key_s)? {
                    if row.stage != "failed" {
                        return Ok(Some(row));
                    }
                    set_task(c, &key_s, "uploading", None, None, None, now)?;
                    c.execute("UPDATE publish_tasks SET input=?2 WHERE key=?1 AND owner=?3", params![key_s, stored_input, c.owner])?;
                } else {
                    c.execute(
                        "INSERT INTO publish_tasks(owner, key, stage, input, created_at, updated_at) VALUES (?4, ?1, 'uploading', ?2, ?3, ?3)",
                        params![key_s, stored_input, now, c.owner],
                    )?;
                }
                Ok(None)
            })
            .await?;
        if let Some(row) = existing {
            return Ok(row);
        }
        self.bump(&["published"]);
        let outcome = match source {
            TaskSource::Input(input) => self.publish_input(&input).await,
            TaskSource::Share(share) => self.publish_share(&share).await,
        };
        let key_s = key.to_string();
        let now = now_ms();
        let row = self
            .db
            .call(move |c| {
                match &outcome {
                    Ok(p) => set_task(c, &key_s, "published", Some(&p.entry), p.obj_id.as_deref(), None, now)?,
                    Err(e) => set_task(c, &key_s, "failed", None, None, Some(e.message()), now)?,
                }
                Ok(get_task(c, &key_s)?.map(|(row, _)| row).unwrap())
            })
            .await?;
        self.bump(&["published", "profile", "reading"]);
        Ok(row)
    }

    /// Where the browser binds an upload (`ndm` finalize with `auto_bind`): a fresh key in the
    /// user's `scratch` bucket, kept 7 days unless a publication binds the object in `published`.
    pub fn upload_target(&self, name: &str) -> HsResult<Value> {
        let name: String = name.chars().map(|c| if c == '/' || c == '\\' || c.is_control() { '_' } else { c }).take(120).collect();
        let name = if name.trim_matches('.').is_empty() { "file".to_string() } else { name };
        let bucket = self.bucket(HOMESTATION_BUCKET_SCRATCH)?;
        Ok(json!({ "bucketId": bucket.to_string(), "key": format!("uploads/{}/{name}", new_id("u")) }))
    }

    /// An attachment for a later publication. `upload_key`: where the browser's upload bound it
    /// in the user's `scratch` bucket, which proves the caller holds it; without one the HTTP
    /// layer checks the caller's NDM read access.
    pub async fn register_object(&self, obj_id: &str, upload_key: Option<&str>) -> HsResult<Value> {
        let root = normalize_obj_id(obj_id);
        if !matches!(obj_type_of(&root).as_deref(), Some(OBJ_TYPE_FILE | OBJ_TYPE_DIR)) {
            return Err(bad("attachment must be a FileObject or DirObject"));
        }
        if let Some(key) = upload_key {
            let binding = self.store.buckets().await?.get(&self.bucket(HOMESTATION_BUCKET_SCRATCH)?, key, None).await.map_err(|e| {
                if buckyos_api::is_no_such_key(&e) {
                    HsError::Unavailable("upload_missing".into())
                } else {
                    bucket_err(e)
                }
            })?;
            if binding.obj_id.as_deref().map(normalize_obj_id).as_deref() != Some(root.as_str()) {
                return Err(HsError::Forbidden("the upload binds another object".into()));
            }
        }
        if !self.store.is_complete(&root).await? { return Err(HsError::Unavailable("upload_missing".into())); }
        let mut pending = vec![root.clone()];
        let mut seen = std::collections::HashSet::new();
        let mut result = None;
        while let Some(id) = pending.pop() {
            if !seen.insert(id.clone()) || crate::objects::is_chunk_id(&id) { continue; }
            let obj = crate::objects::load_local(&self.db, &self.store, &id).await?.ok_or_else(|| HsError::Unavailable("upload_missing".into()))?;
            if id == root { result = Some(obj.body.clone()); }
            pending.extend(crate::objects::object_dependencies(&id, &crate::objects::canonical(&obj.body))?);
        }
        Ok(json!({ "objId": root, "object": result }))
    }

    /// A registered attachment of the kind it claims: a complete FileObject or DirObject,
    /// media of the matching type.
    async fn check_registered(&self, obj_id: &str, kind: &str) -> HsResult<StoredObject> {
        let id = normalize_obj_id(obj_id);
        let lookup = id.clone();
        let obj = self.db.call(move |c| get_object(c, &lookup)).await?.ok_or_else(|| HsError::Unavailable("attachment_not_registered".into()))?;
        if obj.obj_type != if kind == "dir" { OBJ_TYPE_DIR } else { OBJ_TYPE_FILE } {
            return Err(bad("attachment type does not match object"));
        }
        if !self.store.is_complete(&id).await? {
            return Err(HsError::Unavailable("upload_missing".into()));
        }
        if matches!(kind, "image" | "video" | "audio") {
            let mime = obj.body.get("mime").and_then(Value::as_str).unwrap_or_default();
            if !mime.starts_with(&format!("{kind}/")) || obj.body.get("size").and_then(Value::as_u64) == Some(0) {
                return Err(bad("attachment media type does not match object"));
            }
        }
        Ok(obj)
    }

    /// The Feed Object of a post from its input (publish and edit, E3): content type by what
    /// it carries, attachments checked, a long read stored as a `cydir`.
    pub async fn build_post(&self, input: &ContentInput, entry: &str, base_on: Option<String>) -> HsResult<FeedObject> {
        for attachment in &input.attachments {
            self.check_registered(attachment.object.as_deref().unwrap_or_default(), &attachment.kind).await?;
        }
        for cover in input.cover.iter().chain(input.link.as_ref().and_then(|l| l.cover.as_ref())) {
            self.check_registered(cover, "image").await?;
        }
        let text = input.text.trim();
        let text_opt = (!text.is_empty()).then(|| text.to_string());
        let mut obj = FeedObject {
            act: None,
            meta: Default::default(),
            kind: FeedKind::Post,
            comment_type: None,
            publisher: self.cfg.owner.clone(),
            iat: now_s(),
            nonce: Some(new_id("n")),
            entry: Some(entry.to_string()),
            content: None,
            wraps: None,
            references: vec![],
            tags: input.tags.iter().map(|t| t.trim().to_string()).collect(),
            source: None,
            link: None,
            publication_category: input.category.clone(),
            base_on,
            mentions: mentions_of(&input.mentions),
        };
        let video = input.attachments.iter().find(|a| a.kind == "video");
        let audio: Vec<&Attachment> = input.attachments.iter().filter(|a| a.kind == "audio").collect();
        let images: Vec<&Attachment> = input.attachments.iter().filter(|a| a.kind == "image").collect();
        let mut content = if input.attachments.iter().any(|item| matches!(item.kind.as_str(), "file" | "dir")) {
            let mut c = FeedContent::new(FeedContentType::Files, text_opt.clone());
            c.media = input.attachments.iter().map(|item| FeedMediaPart { object: item.object.clone().unwrap(), alt: Some(item.name.clone()) }).collect();
            c
        } else if let Some(article) = &input.article {
            let mut c = FeedContent::new(FeedContentType::Article, text_opt.clone());
            c.title = Some(article.title.trim().to_string());
            c.summary = (!article.summary.trim().is_empty()).then(|| article.summary.trim().to_string());
            obj.wraps = Some(self.store_article(article).await?);
            c
        } else if let Some(link) = &input.link {
            let content_type = if input.category.as_deref() == Some("product") { FeedContentType::Product } else { FeedContentType::Link };
            let mut c = FeedContent::new(content_type, text_opt.clone());
            c.title = Some(link.title.trim().to_string());
            c.summary = (!link.summary.trim().is_empty()).then(|| link.summary.trim().to_string());
            c.cover = link.cover.as_deref().map(normalize_obj_id);
            obj.link = Some(link.url.clone());
            c
        } else if let Some(video) = video {
            let mut c = FeedContent::new(FeedContentType::Video, text_opt.clone());
            c.title = text_opt.as_ref().map(|t| t.chars().take(80).collect());
            c.cover = images.first().and_then(|i| i.object.clone());
            obj.wraps = video.object.clone();
            c
        } else if !audio.is_empty() {
            let mut c = FeedContent::new(FeedContentType::Audio, text_opt.clone());
            c.media = audio.iter().map(|a| FeedMediaPart { object: a.object.clone().unwrap(), alt: None }).collect();
            c
        } else if !images.is_empty() {
            let mut c = FeedContent::new(FeedContentType::Image, text_opt.clone());
            c.media = images.iter().map(|a| FeedMediaPart { object: a.object.clone().unwrap(), alt: Some(a.name.clone()) }).collect();
            c
        } else {
            FeedContent::new(FeedContentType::Text, text_opt.clone())
        };
        if let Some(cover) = &input.cover {
            content.cover = Some(normalize_obj_id(cover));
        }
        content.user_status = user_status_of(&input.user_status);
        obj.content = Some(content);
        Ok(obj)
    }

    /// A long read as one `cydir` (P1): `index.md` and the pictures under `images/`, each the
    /// registered image FileObject. Bound in `scratch` until the publication binds it.
    async fn store_article(&self, article: &ArticleInput) -> HsResult<String> {
        let id = new_id("a");
        let markdown = article.markdown.as_bytes().to_vec();
        let size = markdown.len() as u64;
        let (_, index) = self.store_file(&format!("articles/{id}/index.md"), ARTICLE_INDEX, "text/markdown", markdown, Value::Null).await?;
        let mut root = ndn_lib::DirObject::new(Some(slug(&article.title)));
        root.add_file(ARTICLE_INDEX.to_string(), index, size).map_err(|e| HsError::Internal(e.to_string()))?;
        if !article.images.is_empty() {
            let mut images = ndn_lib::DirObject::new(Some(ARTICLE_IMAGES.to_string()));
            for image in &article.images {
                let file = self.check_registered(&image.object, "image").await?;
                let size = file.body.get("size").and_then(Value::as_u64).unwrap_or(0);
                images.add_file(image.name.clone(), file.body, size).map_err(|e| HsError::Internal(e.to_string()))?;
            }
            let images_id = self.put_dir(&images).await?;
            root.add_directory(ARTICLE_IMAGES.to_string(), ObjId::new(&images_id).map_err(|e| HsError::Internal(e.to_string()))?, images.total_size)
                .map_err(|e| HsError::Internal(e.to_string()))?;
        }
        let dir_id = self.put_dir(&root).await?;
        self.store.bind(&self.bucket(HOMESTATION_BUCKET_SCRATCH)?, &format!("articles/{id}/article"), &dir_id, None).await?;
        Ok(dir_id)
    }

    /// A DirObject into the named store and the object table.
    async fn put_dir(&self, dir: &ndn_lib::DirObject) -> HsResult<String> {
        let (id, body) = dir.gen_obj_id().map_err(|e| HsError::Internal(e.to_string()))?;
        self.store.named().put_object(&id, &body).await.map_err(|e| HsError::Unavailable(format!("named store: {e}")))?;
        let id = id.to_string();
        crate::objects::load_local(&self.db, &self.store, &id).await?.ok_or_else(|| HsError::Internal("directory not stored".into()))?;
        Ok(id)
    }

    async fn publish_input(&self, input: &PublishInput) -> HsResult<Published> {
        let entry = self.own_entry(EntryNamespace::Feed, &new_id("p"));
        let obj = self.build_post(&input.content, &entry, None).await?;
        let published = self.publish_post_object(obj, input.audience.clone(), input.content.category.clone()).await?;
        if input.zone_feed {
            if let Err(e) = self.set_zone_listing(&published.entry, true).await {
                log::warn!("listing {} in the zone feed failed: {e}", published.entry);
            }
        }
        Ok(published)
    }

    pub async fn publish_footprint(&self, object: Option<Value>, footprint_id: Option<String>, audience: Option<AudienceSpec>) -> HsResult<Value> {
        let expected = footprint_id.as_deref().map(parse_obj_id).transpose().map_err(bad)?;
        if expected.as_ref().is_some_and(|id| id.obj_type != OBJ_TYPE_FOOTPRINT) {
            return Err(bad("footprint_id must be a cyfoot"));
        }
        let body = match object {
            Some(body) => body,
            None => {
                let id = expected.as_ref().ok_or_else(|| bad("object or footprint_id required"))?.to_string();
                self.db.call(move |c| get_object(c, &id)).await?.ok_or_else(|| HsError::NotFound("footprint not stored".into()))?.body
            }
        };
        let (footprint, id) = ndn_lib::FootprintObject::from_json_value_checked(body.clone()).map_err(|e| bad(e.to_string()))?;
        if expected.is_some_and(|expected| expected != id) {
            return Err(bad("footprint_id does not match object"));
        }
        if footprint.actor != self.cfg.owner {
            return Err(HsError::Forbidden("only the actor may publish a footprint".into()));
        }
        let audience = audience.unwrap_or_else(|| AudienceSpec::only(&self.cfg.owner));
        audience.validate().map_err(bad)?;
        let id = id.to_string();
        let response = |post: Published, created: bool| json!({
            "footprint_id": id, "entry": post.entry, "obj_id": post.obj_id, "state": post.state, "created": created
        });
        let lookup = id.clone();
        if let Some(post) = self.db.call(move |c| published_record(c, &lookup)).await? {
            return Ok(response(post, false));
        }
        for child in footprint.child_objs() {
            self.check_registered(&child.to_string(), "file").await?;
        }
        self.store.put_fetched_object(&id, &canonical(&body)).await?;
        let record = StoredObject {
            obj_id: id.clone(),
            obj_type: OBJ_TYPE_FOOTPRINT.into(),
            body,
            jwt: None,
            signer: None,
            publisher: Some(self.cfg.owner.clone()),
            verified: true,
            local_only: false,
        };
        let mut content = FeedContent::new(FeedContentType::Footprint, None);
        content.title = footprint.title.or(footprint.place.name).or(footprint.place.address);
        content.cover = footprint.stamp;
        content.media = footprint.attachments.into_iter()
            .filter(|file| Some(file) != content.cover.as_ref())
            .map(|object| FeedMediaPart { object, alt: None })
            .collect();
        let post = FeedObject {
            kind: FeedKind::Post,
            publisher: self.cfg.owner.clone(),
            iat: now_s(),
            entry: Some(self.own_entry(EntryNamespace::Feed, &new_id("p"))),
            wraps: Some(id.clone()),
            content: Some(content),
            act: None,
            comment_type: None,
            nonce: None,
            references: vec![],
            tags: vec![],
            source: None,
            link: None,
            publication_category: None,
            base_on: None,
            mentions: None,
            meta: Default::default(),
        };
        let (published, created) = self.publish_post_with_record(post, audience, None, Some(record)).await?;
        Ok(response(published, created))
    }

    pub async fn publish_post_object(&self, obj: FeedObject, audience: AudienceSpec, category: Option<String>) -> HsResult<Published> {
        self.publish_post_with_record(obj, audience, category, None).await.map(|(result, _)| result)
    }

    async fn publish_post_with_record(&self, obj: FeedObject, audience: AudienceSpec, category: Option<String>, record: Option<StoredObject>) -> HsResult<(Published, bool)> {
        let entry = obj.entry.clone().ok_or_else(|| bad("post needs an entry"))?;
        let mentioned = obj.mentions.clone().map(|m| m.dids).unwrap_or_default();
        let (published, created) = self
            .publish_version_with_record(NewVersion {
                entry: entry.clone(),
                kind: EntryKind::Post,
                audience: Some(audience.clone()),
                target: None,
                category,
                obj_type: OBJ_TYPE_FEED,
                claims: obj.to_value(),
            }, record)
            .await?;
        if !created {
            return Ok((published, false));
        }
        let mut recipients = self.audience_recipients(&audience).await;
        if audience.is_public() {
            recipients.extend(self.collector_dids().await);
        }
        recipients.extend(self.mention_recipients(&audience, &mentioned).await?);
        recipients.sort();
        recipients.dedup();
        let objects = vec![published.obj_id.clone().unwrap(), published.head_obj_id.clone()];
        self.enqueue_delivery(Some(&entry), &objects, &recipients, None, !audience.is_public()).await?;
        Ok((published, true))
    }

    /// Mentioned people the audience already lets read the post: a mention never widens it (P10).
    pub async fn mention_recipients(&self, audience: &AudienceSpec, dids: &[String]) -> HsResult<Vec<String>> {
        let mut out = Vec::new();
        for did in dids.iter().filter(|d| *d != &self.cfg.owner) {
            let reader = crate::audience::Reader::Did(did.clone());
            let relations = if audience.is_public() || matches!(audience, AudienceSpec::Dids { .. }) {
                Default::default()
            } else {
                self.reader_relations(&reader).await?
            };
            if crate::audience::allows(audience, &reader, &relations) {
                out.push(did.clone());
            }
        }
        Ok(out)
    }

    /// The owner's private capture behind a quote-forward, with the name of where it came from.
    async fn capture_of(&self, capture_id: &str) -> HsResult<(String, FeedObject, Option<String>)> {
        let id = normalize_obj_id(capture_id);
        let lookup = id.clone();
        let (stored, feed, name) = self
            .db
            .call(move |c| Ok((get_object(c, &lookup)?, crate::objects::get_feed(c, &lookup)?, crate::spider::source_name(c, &lookup)?)))
            .await?;
        let (Some(stored), Some(feed)) = (stored, feed) else { return Err(HsError::NotFound("no such capture".into())) };
        if !stored.local_only || feed.source.is_none() {
            return Err(bad("only private captures can be shared"));
        }
        Ok((id, feed, name))
    }

    /// `publish.share_target` (K11): whether a quote-forward of this capture may carry its full
    /// text, and the bytes of `published` that takes.
    pub async fn share_target(&self, capture_id: &str) -> HsResult<ShareTarget> {
        let (_, feed, _) = self.capture_of(capture_id).await?;
        self.full_target(&feed).await
    }

    /// The full text is what the capture wraps plus its pictures besides the cover (the card
    /// has the cover either way): allowed when it is held here, the setting is on and it fits
    /// the space left for publications.
    async fn full_target(&self, feed: &FeedObject) -> HsResult<ShareTarget> {
        let deny = |reason: &str, full_bytes: u64| ShareTarget { full_allowed: false, full_bytes, reason: Some(reason.into()) };
        let Some(wraps) = feed.wraps.as_deref() else { return Ok(deny("no_full_text", 0)) };
        let cover = feed.content.as_ref().and_then(|c| c.cover.as_deref()).map(normalize_obj_id);
        let mut parts = vec![normalize_obj_id(wraps)];
        for media in feed.content.iter().flat_map(|c| c.media.iter()) {
            let id = normalize_obj_id(&media.object);
            if Some(&id) != cover.as_ref() && !parts.contains(&id) {
                parts.push(id);
            }
        }
        let mut full_bytes = 0;
        for part in &parts {
            match crate::objects::load_local(&self.db, &self.store, part).await? {
                Some(obj) => full_bytes += obj.body.get("size").or_else(|| obj.body.get("total_size")).and_then(Value::as_u64).unwrap_or(0),
                None => return Ok(deny("unavailable", full_bytes)),
            }
        }
        if !self.settings().await?.forward_full_text {
            return Ok(deny("disabled", full_bytes));
        }
        if self.published_room().await.is_some_and(|room| room < full_bytes) {
            return Ok(deny("quota", full_bytes));
        }
        Ok(ShareTarget { full_allowed: true, full_bytes, reason: None })
    }

    /// Bytes still free for publications: the `published` bucket's own limit and the user's
    /// pool when it is enforced. `None` when neither limits or the quota is not readable (the
    /// bucket still refuses a put beyond it).
    async fn published_room(&self) -> Option<u64> {
        let bucket = self.bucket(HOMESTATION_BUCKET_PUBLISHED).ok()?;
        let view = match self.store.buckets().await.ok()?.call("bucket.get_quota", json!({ "bucket_id": bucket })).await {
            Ok(v) => serde_json::from_value::<buckyos_api::bucket_client::QuotaView>(v).ok()?,
            Err(e) => {
                log::warn!("quota of {bucket} unavailable: {e}");
                return None;
            }
        };
        let mut room = view.bucket.max_bytes.map(|max| max.saturating_sub(view.bucket.usage.unique_bytes));
        if let Some(pool) = view.pool.filter(|p| p.enforced) {
            if let Some(max) = pool.max_bytes {
                let left = max.saturating_sub(pool.usage);
                room = Some(room.map_or(left, |r| r.min(left)));
            }
        }
        room
    }

    /// Quote-forward of a private capture (§5.6, K11): a post of the owner's words with a card
    /// of the capture — title, summary cut to 200 characters, cover, source name, original
    /// link — and, only with `full`, what the capture wraps and its pictures. The capture
    /// stays local, so the card lives in the new object.
    async fn publish_share(&self, share: &ShareInput) -> HsResult<Published> {
        let (id, feed, name) = self.capture_of(&share.capture).await?;
        if share.full {
            let target = self.full_target(&feed).await?;
            if !target.full_allowed {
                return Err(bad(format!("homestation.share.fullNotAllowed: {}", target.reason.unwrap_or_default())));
            }
        }
        let source = feed.source.clone().expect("a capture has a source");
        let captured = feed.content.clone().unwrap_or_else(|| FeedContent::new(FeedContentType::Link, None));
        // With `full` the forward carries what the capture wraps, so it keeps the type that matches it.
        let keeps_type = share.full
            && matches!(captured.content_type, FeedContentType::Article | FeedContentType::Product | FeedContentType::Event);
        let content_type = if keeps_type { captured.content_type.clone() } else { FeedContentType::Link };
        let mut content = FeedContent::new(content_type, Some(share.text.trim().to_string()));
        content.title = captured
            .title
            .filter(|t| !t.trim().is_empty())
            .or_else(|| url::Url::parse(&source.original_url).ok().and_then(|u| u.host_str().map(str::to_string)));
        content.summary = captured.summary.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(|s| {
            if s.chars().count() > SHARE_SUMMARY_CHARS {
                format!("{}…", s.chars().take(SHARE_SUMMARY_CHARS - 1).collect::<String>())
            } else {
                s.to_string()
            }
        });
        content.cover = captured.cover;
        if share.full {
            content.media = captured.media;
        }
        let name = source.name.clone().or(name).map(|n| n.trim().chars().take(FEED_MAX_SOURCE_NAME).collect::<String>()).filter(|n| !n.is_empty());
        let entry = self.own_entry(EntryNamespace::Feed, &new_id("clip"));
        let obj = FeedObject {
            act: None,
            meta: Default::default(),
            kind: FeedKind::Post,
            comment_type: None,
            publisher: self.cfg.owner.clone(),
            iat: now_s(),
            nonce: Some(new_id("n")),
            entry: Some(entry.clone()),
            content: Some(content),
            wraps: if share.full { feed.wraps.clone() } else { None },
            references: vec![],
            tags: feed.tags.clone(),
            link: feed.link.clone().or_else(|| Some(source.original_url.clone())),
            source: Some(FeedSource { name, section: None, ..source }),
            publication_category: None,
            base_on: None,
            mentions: None,
        };
        validate_feed_object(&obj).map_err(bad)?;
        let published = self.publish_post_object(obj, share.audience.clone(), None).await?;
        let shared = published.obj_id.clone().unwrap();
        let entry2 = entry.clone();
        self.db
            .call(move |c| {
                c.execute(
                    "INSERT OR REPLACE INTO capture_shares(owner, capture_id, shared_id, entry) VALUES (?4, ?1, ?2, ?3)",
                    params![id, shared, entry2, c.owner],
                )?;
                Ok(())
            })
            .await?;
        self.bump(&["reading"]);
        Ok(published)
    }

    /// `publish.share_capture {capture_id, text, full?, audience?}`: the words are required;
    /// `full` only when `share_target` allows it. One forward per capture (key `share-<ObjId>`).
    pub async fn share_capture(&self, capture_id: &str, text: &str, full: bool, audience: Option<AudienceSpec>) -> HsResult<PublishTaskRow> {
        let text = text.trim();
        if text.is_empty() {
            return Err(bad("homestation.validation.commentEmpty"));
        }
        if text.chars().count() > MAX_TEXT_CHARS {
            return Err(bad("homestation.validation.textTooLong"));
        }
        let audience = match audience {
            Some(audience) => audience,
            None => self.settings().await?.default_audience,
        };
        audience.validate().map_err(bad)?;
        let (capture, feed, _) = self.capture_of(capture_id).await?;
        if full {
            let target = self.full_target(&feed).await?;
            if !target.full_allowed {
                return Err(bad(format!("homestation.share.fullNotAllowed: {}", target.reason.unwrap_or_default())));
            }
        }
        let key = format!("share-{capture}");
        self.run_task(&key, TaskSource::Share(ShareInput { capture, text: text.to_string(), full, audience }), None).await
    }

    /// Store bytes as a single-chunk FileObject (`cyfile`), the content-reference form (§5.5).
    pub async fn store_text_file(&self, scratch_key: &str, name: &str, mime: &str, data: &[u8]) -> HsResult<String> {
        let (obj_id, _) = self.store_file(scratch_key, name, mime, data.to_vec(), Value::Null).await?;
        Ok(obj_id)
    }

    /// Bytes this station produced (an article body, a page snapshot), bound at `scratch_key` in
    /// `scratch` until a publication binds them in `published`.
    pub async fn store_file(&self, scratch_key: &str, name: &str, mime: &str, data: Vec<u8>, extra_meta: Value) -> HsResult<(String, Value)> {
        let chunk_id = crate::objects::chunk_id_of(&data)?;
        let size = data.len() as u64;
        let mut file = ndn_lib::FileObject::new(name.to_string(), size, chunk_id.clone());
        file.apply_media_meta(&ndn_lib::probe_media_meta(&ndn_lib::MemoryByteSource::new(&data), name, Some(mime)).await);
        if let Value::Object(map) = extra_meta {
            for (k, v) in map {
                if !v.is_null() {
                    file.meta.insert(k, v);
                }
            }
        }
        let body = serde_json::to_value(&file)?;
        let (obj_id, jcs) = obj_id_of(OBJ_TYPE_FILE, &body).map_err(bad)?;
        let scratch = self.bucket(HOMESTATION_BUCKET_SCRATCH)?;
        self.store.put_bound_file(&scratch, scratch_key, &chunk_id, &data, &obj_id, &jcs, Some(mime.to_string())).await?;
        let stored = StoredObject {
            obj_id: obj_id.clone(),
            obj_type: OBJ_TYPE_FILE.into(),
            body: body.clone(),
            jwt: None,
            signer: None,
            publisher: None,
            verified: true,
            local_only: false,
        };
        let now = now_ms();
        self.db.call(move |c| put_object(c, &stored, Some("upload"), now)).await?;
        Ok((obj_id, body))
    }
}

/// FileObjects and DirObjects among a Feed Object's content parts, in binding order.
pub fn file_parts(feed: &FeedObject) -> Vec<String> {
    feed.content_parts().into_iter().filter(|p| is_file(p)).collect()
}

pub(crate) fn is_file(id: &str) -> bool {
    matches!(obj_type_of(id).as_deref(), Some(OBJ_TYPE_FILE | OBJ_TYPE_DIR))
}

/// The objects a card of `feed` shows: its own parts, the item it wraps or comments on, and that item's parts.
pub(crate) fn shown_parts(conn: &Conn, feed: &FeedObject) -> HsResult<Vec<String>> {
    let mut parts = feed.content_parts();
    for inner in [feed.wraps.as_deref().map(normalize_obj_id), feed.comment_target_key()].into_iter().flatten() {
        if let Some(inner_feed) = crate::objects::get_feed(conn, &inner)? {
            parts.push(inner);
            parts.extend(inner_feed.content_parts());
        }
    }
    Ok(parts)
}

fn version_files(obj: &StoredObject) -> Vec<String> {
    match obj.obj_type.as_str() {
        OBJ_TYPE_FEED => serde_json::from_value::<FeedObject>(obj.body.clone()).map(|f| file_parts(&f)).unwrap_or_default(),
        _ => vec![],
    }
}

fn part_mime(conn: &Conn, id: &str) -> HsResult<Option<String>> {
    let file = get_object(conn, id)?.map(|o| o.body).unwrap_or_default();
    Ok(file.get("mime").and_then(Value::as_str).map(str::to_string))
}

/* ── bucket bindings of the owner's entries (design/homestation/HomeStation Durable Data Schema.md) ── */

impl Station {
    /// One of this user's buckets, `user/homestation/<user>/<name>`.
    pub fn bucket(&self, name: &str) -> HsResult<BucketId> {
        BucketId::user(buckyos_api::HOMESTATION_SERVICE_NAME, &self.cfg.user, name).map_err(|e| HsError::Internal(format!("bucket {name}: {e}")))
    }

    fn entry_key(&self, entry: &str) -> HsResult<(EntryNamespace, String)> {
        match EntryRef::parse(entry).map_err(bad)? {
            EntryRef::Path { home, namespace, key } if home == self.home() => Ok((namespace, key)),
            EntryRef::Path { .. } => Err(bad("entry is not in this user's home")),
            EntryRef::Did(_) => Err(bad("DID entries are published through their name document")),
        }
    }

    /// Key prefix of an own entry in `entries` and `published`: `<namespace>/<entry key>`.
    fn entry_prefix(&self, entry: &str) -> HsResult<String> {
        let (namespace, key) = self.entry_key(entry)?;
        Ok(format!("{}/{key}", namespace.as_str()))
    }

    /// Binds one version of an own entry: the object at `<prefix>/<version>` in `entries`,
    /// its n-th file at `<prefix>/<version>/<n>` in `published`.
    async fn bind_version(&self, entry: &str, obj: &StoredObject) -> HsResult<()> {
        let prefix = self.entry_prefix(entry)?;
        let files = version_files(obj);
        let lookup = files.clone();
        let mimes = self.db.call(move |c| lookup.iter().map(|f| part_mime(c, f)).collect::<HsResult<Vec<_>>>()).await?;
        let published = self.bucket(HOMESTATION_BUCKET_PUBLISHED)?;
        for (n, (part, mime)) in files.iter().zip(mimes).enumerate() {
            self.store.bind(&published, &format!("{prefix}/{}/{n}", obj.obj_id), part, mime).await?;
        }
        let entries = self.bucket(HOMESTATION_BUCKET_ENTRIES)?;
        self.store.put_bound_object(&entries, &format!("{prefix}/{}", obj.obj_id), &obj.obj_id, &canonical(&obj.body)).await
    }

    pub(crate) async fn bound_keys(&self, bucket: &BucketId, prefix: &str) -> HsResult<Vec<String>> {
        let client = self.store.buckets().await?;
        let mut keys = Vec::new();
        let mut start_after = None;
        loop {
            let req = ListRequest { prefix: prefix.to_string(), start_after, ..Default::default() };
            let page = client.list_objects(bucket, &req).await.map_err(bucket_err)?;
            keys.extend(page.items.into_iter().map(|b| b.key));
            match page.next_start_after {
                Some(next) => start_after = Some(next),
                None => return Ok(keys),
            }
        }
    }

    /// Brings an own entry's bindings to its Head: every version and its files while Active,
    /// nothing once withdrawn (撤回 = 解绑).
    pub async fn sync_entry_bindings(&self, entry: &str) -> HsResult<()> {
        let prefix = self.entry_prefix(entry)?;
        let entry_s = entry.to_string();
        let versions = self
            .db
            .call(move |c| {
                if get_head(c, &entry_s)?.is_none_or(|h| h.state != HeadState::Active) {
                    return Ok(vec![]);
                }
                let mut out = Vec::new();
                for version in provided_versions(c, &entry_s)? {
                    out.extend(get_object(c, &version)?);
                }
                Ok(out)
            })
            .await?;
        let (entries, published) = (self.bucket(HOMESTATION_BUCKET_ENTRIES)?, self.bucket(HOMESTATION_BUCKET_PUBLISHED)?);
        let mut wanted: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for obj in &versions {
            let key = format!("{prefix}/{}", obj.obj_id);
            let files = (0..version_files(obj).len()).map(|n| format!("{key}/{n}")).collect();
            wanted.insert(key, files);
        }
        let bound_entries = self.bound_keys(&entries, &format!("{prefix}/")).await?;
        let bound_files = self.bound_keys(&published, &format!("{prefix}/")).await?;
        for obj in &versions {
            let key = format!("{prefix}/{}", obj.obj_id);
            if !bound_entries.contains(&key) || wanted[&key].iter().any(|f| !bound_files.contains(f)) {
                self.bind_version(entry, obj).await?;
            }
        }
        let client = self.store.buckets().await?;
        for key in bound_entries.iter().filter(|k| !wanted.contains_key(*k)) {
            client.delete(&entries, key, None).await.map_err(bucket_err)?;
        }
        for key in bound_files.iter().filter(|k| !wanted.values().flatten().any(|f| f == *k)) {
            client.delete(&published, key, None).await.map_err(bucket_err)?;
        }
        Ok(())
    }

    /// Every file of the versions of an own entry: all of them, or those others may read.
    pub(crate) async fn entry_files(&self, entry: &str, with_hidden: bool) -> HsResult<Vec<String>> {
        let entry_s = entry.to_string();
        self.db
            .call(move |c| {
                let mut files = Vec::new();
                let versions = if with_hidden { entry_versions(c, &entry_s)? } else { provided_versions(c, &entry_s)? };
                for version in versions {
                    files.extend(get_object(c, &version)?.iter().flat_map(version_files));
                }
                Ok(files)
            })
            .await
    }

    /// Brings an own entry's public provision to its Head and audience: the files of an active
    /// public entry are readable by anyone on `/ndn/` (bucket design §4.6.5), nothing else is.
    /// A file the owner cannot be shown to hold (bytes this station produced, say) stays
    /// on `/home/<user>/objects/<id>/content` only.
    pub async fn sync_public_provision(&self, entry: &str) -> HsResult<()> {
        let entry_s = entry.to_string();
        let public = self
            .db
            .call(move |c| {
                let active = get_head(c, &entry_s)?.is_some_and(|h| h.state == HeadState::Active);
                Ok(active && get_entry(c, &entry_s)?.is_some_and(|row| row.audience.is_public()))
            })
            .await?;
        let all = self.entry_files(entry, true).await?;
        if all.is_empty() {
            return Ok(());
        }
        let client = self.store.buckets().await?;
        if !public {
            client.withdraw_public(entry, None).await.map_err(bucket_err)?;
            return Ok(());
        }
        let files = self.entry_files(entry, false).await?;
        for file in all.iter().filter(|f| !files.contains(f)) {
            if let Err(e) = client.withdraw_public(entry, Some(file)).await {
                log::debug!("{file} of a hidden version of {entry} not withdrawn from /ndn/: {e}");
            }
        }
        for file in files {
            match client.provide_public(entry, &file, &self.cfg.user).await {
                Ok(_) => {}
                Err(e) if matches!(buckyos_api::bucket_error_code(&e), Some("not_held" | "content_not_available")) => {
                    log::info!("{file} of {entry} is not provided on /ndn/: {e}");
                }
                Err(e) => return Err(bucket_err(e)),
            }
        }
        Ok(())
    }

    async fn settle_public(&self, entry: &str) {
        if let Err(e) = self.sync_public_provision(entry).await {
            log::warn!("public provision of {entry} not settled: {e}");
        }
    }

    /// At startup: a crash may have left a provision behind its entry.
    pub async fn reconcile_public_provision(&self) -> HsResult<()> {
        let mut entries: std::collections::BTreeSet<String> = self
            .db
            .call(|c| {
                let mut stmt = c.prepare("SELECT entry, audience FROM published WHERE owner=?1")?;
                let rows = stmt.query_map([c.owner], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
                Ok(rows.into_iter().filter(|(_, audience)| audience.contains("\"public\"")).map(|(entry, _)| entry).collect())
            })
            .await?;
        let listed = self.store.buckets().await?.list_public().await.map_err(bucket_err)?;
        entries.extend(listed.into_iter().map(|(entry, _)| entry).filter(|entry| self.entry_key(entry).is_ok()));
        for entry in entries {
            self.settle_public(&entry).await;
        }
        Ok(())
    }

    async fn settle_bindings(&self, entry: &str) {
        if let Err(e) = self.sync_entry_bindings(entry).await {
            log::warn!("bindings of {entry} not settled: {e}");
        }
    }
}

pub const ARTICLE_INDEX: &str = "index.md";
pub const ARTICLE_IMAGES: &str = "images";

fn slug(title: &str) -> String {
    let s: String = title
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(40)
        .collect();
    if s.is_empty() {
        "article".into()
    } else {
        s
    }
}
