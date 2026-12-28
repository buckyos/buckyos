//! Resource Preparation (§8.3): make a candidate's referenced objects and data available by
//! ObjId from any holder, checked by hash. "Local" and "depends on a reachable source" stay
//! distinct (§8.3, A06).

use crate::error::{HsError, HsResult};
use crate::ingress::Arrival;
use crate::objects::{bucket_err, canonical, get_object, has_object};
use crate::protocol::*;
use crate::{now_ms, Station};
use buckyos_api::bucket_client::Origin;
use buckyos_api::{HOMESTATION_BUCKET_FOLLOWING, HOMESTATION_BUCKET_FOLLOWING_ENTRIES};
use rusqlite::params;
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceState {
    Local,
    Reachable,
    Preparing,
    Unavailable,
    /// Every holder asked answered that this reader may not have it.
    Denied,
}

impl ResourceState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Reachable => "reachable",
            Self::Preparing => "preparing",
            Self::Unavailable => "unavailable",
            Self::Denied => "denied",
        }
    }
    pub fn parse(v: &str) -> Self {
        match v {
            "local" => Self::Local,
            "reachable" => Self::Reachable,
            "unavailable" => Self::Unavailable,
            "denied" => Self::Denied,
            _ => Self::Preparing,
        }
    }
    fn worst(self, other: Self) -> Self {
        let rank = |s: Self| match s {
            Self::Local => 0,
            Self::Reachable => 1,
            Self::Preparing => 2,
            Self::Denied => 3,
            Self::Unavailable => 4,
        };
        if rank(other) > rank(self) {
            other
        } else {
            self
        }
    }
    /// Nothing to show, whether or not trying again can help.
    pub fn is_missing(self) -> bool {
        matches!(self, Self::Unavailable | Self::Denied)
    }
}

/// What asking the holders one after the other came to when none gave the content. Only a
/// refusal by every one of them is final: one that is away or lost the bytes may have them later.
struct Refusals {
    all: bool,
}

impl Refusals {
    fn new(holders: &[String]) -> Self {
        Refusals { all: !holders.is_empty() }
    }
    fn heard(&mut self, error: &HsError) {
        self.all &= matches!(error, HsError::Forbidden(_));
    }
    fn state(&self) -> ResourceState {
        if self.all {
            ResourceState::Denied
        } else {
            ResourceState::Unavailable
        }
    }
}

fn not_shared() -> HsError {
    HsError::Forbidden("its publisher does not share it with you".into())
}

/// Where prepared content of another publisher's object is kept: its key in
/// `following-entries` (its files go under `<key>/<file id>` in `following`) and its origin.
pub(crate) struct Following {
    key: String,
    origin: Origin,
}

/// The longest wait before resources that could not be fetched are tried again.
const MAX_RETRY_WAIT: Duration = Duration::from_secs(3600);

/// Candidates whose resources could not be fetched and when selection tries each again. Only in
/// memory: after a restart each is tried once more.
#[derive(Default)]
pub(crate) struct Retries(Mutex<HashMap<String, Retry>>);

struct Retry {
    /// Failed tries that were due; each doubles the wait.
    failures: u32,
    due: Instant,
    /// Try once more before `due`: the source was heard of.
    early: bool,
}

impl Retries {
    /// The wait starts at `first` and doubles. A failure before it is over (the source was heard
    /// of, the owner opened the candidate, a reading rule matched it) leaves it as it was.
    pub(crate) fn failed(&self, obj_id: &str, first: Duration, now: Instant) {
        let mut retries = self.0.lock().unwrap();
        let retry = retries.entry(obj_id.to_string()).or_insert(Retry { failures: 0, due: now, early: false });
        retry.early = false;
        if retry.due <= now {
            retry.due = now + first.saturating_mul(1 << retry.failures.min(16)).min(MAX_RETRY_WAIT);
            retry.failures += 1;
        }
    }

    pub(crate) fn waiting(&self, now: Instant) -> HashSet<String> {
        self.0.lock().unwrap().iter().filter(|(_, r)| r.due > now && !r.early).map(|(id, _)| id.clone()).collect()
    }

    /// One more try at once. If it fails too, the next is when it was due anyway: a source that
    /// keeps posting does not push it back.
    fn hurry(&self, obj_ids: &[String]) {
        let mut retries = self.0.lock().unwrap();
        for id in obj_ids {
            if let Some(retry) = retries.get_mut(id) {
                retry.early = true;
            }
        }
    }

    pub(crate) fn forget(&self, obj_ids: &[String]) {
        self.0.lock().unwrap().retain(|id, _| !obj_ids.contains(id));
    }
}

impl Station {
    /// `did` is reachable again or sent something new: candidates that wait for its resources
    /// are tried in the next selection pass.
    pub(crate) async fn retry_resources_from(&self, did: &str) -> HsResult<()> {
        if self.retries.waiting(Instant::now()).is_empty() {
            return Ok(());
        }
        let did = did.to_string();
        let ids = self
            .db
            .call(move |c| {
                let mut stmt = c.prepare(
                    "SELECT c.obj_id FROM candidates c
                     LEFT JOIN feed_index f ON f.owner=c.owner AND f.obj_id=c.obj_id
                     LEFT JOIN feed_index w ON w.owner=c.owner AND w.obj_id=f.wraps
                     WHERE c.owner=?2 AND (c.publisher=?1 OR w.publisher=?1)",
                )?;
                let ids = stmt.query_map(params![did, c.owner], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
                Ok(ids)
            })
            .await?;
        self.retries.hurry(&ids);
        Ok(())
    }

    /// Holders worth asking for objects referenced by `obj_id`: its publisher, then whoever
    /// pushed it or whose stream carried it.
    async fn holders_of(&self, obj_id: &str) -> HsResult<Vec<String>> {
        let id = obj_id.to_string();
        let (publisher, paths) = self
            .db
            .call(move |c| {
                let publisher: Option<String> = c
                    .query_row("SELECT publisher FROM feed_index WHERE obj_id=?1 AND owner=?2", [&id, c.owner], |r| r.get(0))
                    .ok();
                let paths: Option<String> =
                    c.query_row("SELECT source_paths FROM candidates WHERE obj_id=?1 AND owner=?2", [&id, c.owner], |r| r.get(0)).ok();
                Ok((publisher, paths))
            })
            .await?;
        let mut holders = Vec::new();
        if let Some(p) = publisher {
            holders.push(p);
        }
        for path in serde_json::from_str::<Vec<Value>>(&paths.unwrap_or_default()).unwrap_or_default() {
            for key in ["sender", "collector"] {
                if let Some(d) = path.get(key).and_then(Value::as_str) {
                    holders.push(d.to_string());
                }
            }
        }
        holders.retain(|h| h != &self.cfg.owner);
        holders.dedup();
        Ok(holders)
    }

    /// `Local` once the object is held here, else why it is not.
    async fn ensure_object(&self, obj_id: &str, holders: &[String]) -> HsResult<ResourceState> {
        let id = obj_id.to_string();
        if self.db.call(move |c| has_object(c, &id)).await? {
            return Ok(ResourceState::Local);
        }
        if crate::objects::load_local(&self.db, &self.store, obj_id).await?.is_some() {
            return Ok(ResourceState::Local);
        }
        let mut refusals = Refusals::new(holders);
        for holder in holders {
            match self.fetch_object_from(holder, obj_id, Arrival::Fetch).await {
                Ok(()) => return Ok(ResourceState::Local),
                Err(e) => {
                    log::debug!("{obj_id} not available from {holder}: {e}");
                    refusals.heard(&e);
                }
            }
        }
        Ok(refusals.state())
    }

    /// Fetches what a file of another publisher's post needs into the zone named store and
    /// binds it in `following` under the post (ambient: the descriptor is kept, the bytes are a
    /// cache). Without `following` (the owner's own objects) nothing is fetched into the store:
    /// what is not local stays reachable by ObjId.
    async fn prepare_file(&self, file_id: &str, holders: &[String], following: Option<&Following>) -> HsResult<ResourceState> {
        let mut pending = vec![file_id.to_string()];
        let mut seen = HashSet::new();
        let mut state = ResourceState::Local;
        let mut fetched_bytes = 0u64;
        while let Some(id) = pending.pop() {
            if !seen.insert(id.clone()) { continue; }
            if seen.len() > 100_000 { return Err(crate::error::bad("attachment tree is too large")); }
            if crate::objects::is_chunk_id(&id) {
                if self.store.has_chunk(&id).await { continue; }
                let size = ndn_lib::ChunkId::new(&id).ok().and_then(|chunk| chunk.get_length()).unwrap_or(self.cfg.max_prefetch_bytes);
                if following.is_none() || !self.cfg.prefetch || fetched_bytes.saturating_add(size) > self.cfg.max_prefetch_bytes {
                    state = state.worst(ResourceState::Reachable);
                    continue;
                }
                let mut stored = false;
                let mut refusals = Refusals::new(holders);
                for holder in holders {
                    match self.fetch_chunk_from(holder, &id, self.cfg.max_prefetch_bytes).await {
                        Ok(data) => {
                            fetched_bytes += data.len() as u64;
                            self.store.put_fetched_chunk(&id, &data).await?;
                            stored = true;
                            break;
                        }
                        Err(e) => refusals.heard(&e),
                    }
                }
                if !stored { state = state.worst(refusals.state()); }
                continue;
            }
            let held = self.ensure_object(&id, holders).await?;
            if held.is_missing() { return Ok(held); }
            let lookup = id.clone();
            let Some(object) = self.db.call(move |c| get_object(c, &lookup)).await? else { return Ok(ResourceState::Unavailable) };
            let body = canonical(&object.body);
            if following.is_some() {
                self.store.put_fetched_object(&id, &body).await?;
            }
            pending.extend(crate::objects::object_dependencies(&id, &body)?);
        }
        if let Some(following) = following {
            let key = format!("{}/{file_id}", following.key);
            let bucket = self.bucket(HOMESTATION_BUCKET_FOLLOWING)?;
            if let Err(e) = self.store.bind_prepared(&bucket, &key, file_id, following.origin.clone()).await {
                log::warn!("prepared {file_id} not bound in {bucket}: {e}");
            }
        }
        let root = file_id.to_string();
        self.db.call(move |c| {
            let entries = c
                .prepare("SELECT entry FROM object_grants WHERE obj_id=?1 AND owner=?2")?
                .query_map([&root, c.owner], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            for entry in entries { crate::publish::grant(c, &root, &entry, 0)?; }
            Ok(())
        }).await?;
        Ok(state)
    }

    /// What another publisher's Feed Object is kept under in `following-entries` and its
    /// files under in `following`; none for the owner's own objects.
    fn following(&self, feed: &FeedObject, key: String) -> Option<Following> {
        if feed.publisher == self.cfg.owner {
            return None;
        }
        let source = feed.entry.clone().filter(|e| e.starts_with("https://") || e.starts_with("did:")).unwrap_or_else(|| feed.publisher.clone());
        Some(Following { key, origin: Origin { author: feed.publisher.clone(), source, collected_at: now_ms(), proof: None } })
    }

    async fn bind_following_object(&self, obj_id: &str, following: &Following) {
        let id = obj_id.to_string();
        let body = match self.db.call(move |c| get_object(c, &id)).await {
            Ok(Some(obj)) => canonical(&obj.body),
            Ok(None) => return,
            Err(e) => return log::warn!("{obj_id} not bound in following: {e}"),
        };
        let bound = async {
            self.store.put_fetched_object(obj_id, &body).await?;
            self.store.bind_prepared(&self.bucket(HOMESTATION_BUCKET_FOLLOWING_ENTRIES)?, &following.key, obj_id, following.origin.clone()).await
        };
        if let Err(e) = bound.await {
            log::warn!("{obj_id} not bound in following: {e}");
        }
    }

    /// Objects that left the reading list, expired as candidates or were unsaved stop holding
    /// what was prepared for them, unless they are still read, pending or saved and their
    /// entry is not withdrawn (L7: a withdrawal deletes the copies whoever kept them).
    pub(crate) async fn release_following(&self, obj_ids: Vec<String>) {
        if obj_ids.is_empty() {
            return;
        }
        let released = self
            .db
            .call(move |c| {
                let mut out = Vec::new();
                for id in obj_ids {
                    let kept: bool = c.query_row(
                        "SELECT (EXISTS(SELECT 1 FROM reading WHERE obj_id=?1 AND owner=?2)
                           OR EXISTS(SELECT 1 FROM candidates WHERE obj_id=?1 AND owner=?2 AND selection!='admitted')
                           OR EXISTS(SELECT 1 FROM personal WHERE obj_id=?1 AND owner=?2 AND (bookmark_on=1 OR read_later=1)))
                           AND NOT EXISTS(SELECT 1 FROM feed_index f JOIN heads h ON h.owner=f.owner AND h.entry=f.entry
                                          WHERE f.obj_id=?1 AND f.owner=?2 AND h.state='withdrawn')",
                        [&id, c.owner],
                        |r| r.get(0),
                    )?;
                    if !kept {
                        out.push(id);
                    }
                }
                Ok(out)
            })
            .await;
        let released = match released {
            Ok(ids) => ids,
            Err(e) => return log::warn!("following release check failed: {e}"),
        };
        for id in released {
            if let Err(e) = self.unbind_following(&id).await {
                log::warn!("following of {id} not released: {e}");
            }
        }
    }

    async fn unbind_following(&self, obj_id: &str) -> HsResult<()> {
        let client = self.store.buckets().await?;
        for name in [HOMESTATION_BUCKET_FOLLOWING_ENTRIES, HOMESTATION_BUCKET_FOLLOWING] {
            let bucket = self.bucket(name)?;
            let nested = format!("{obj_id}/");
            for key in self.bound_keys(&bucket, obj_id).await? {
                if key == obj_id || key.starts_with(&nested) {
                    client.delete(&bucket, &key, None).await.map_err(bucket_err)?;
                }
            }
        }
        Ok(())
    }

    /// A followed entry was withdrawn (L7, §16.4 按通知删除): every copy of its versions goes,
    /// whether it sits in the reading list, among candidates, in a private bookmark or in read
    /// later — the prepared objects and files, the content of the stored object and the
    /// descriptors of files nothing else uses. What stays is a placeholder of each version
    /// (who, when, which entry) and the owner's own records, so cards and bookmarks show
    /// "withdrawn". Only `feed` entries: interactions can be switched on again.
    pub(crate) async fn forget_withdrawn(&self, entry: &str) {
        if let Err(e) = self.forget_withdrawn_entry(entry).await {
            log::warn!("copies of the withdrawn {entry} not deleted: {e}");
        }
    }

    async fn forget_withdrawn_entry(&self, entry: &str) -> HsResult<()> {
        if !matches!(EntryRef::parse(entry), Ok(EntryRef::Path { namespace: EntryNamespace::Feed, .. })) {
            return Ok(());
        }
        let entry_s = entry.to_string();
        let owner = self.cfg.owner.clone();
        let forgotten: Vec<(String, Vec<String>, Vec<String>)> = self
            .db
            .call(move |c| {
                let tx = c.transaction()?;
                let mut out = Vec::new();
                for version in crate::publish::entry_versions(&tx, &entry_s)? {
                    let Some(obj) = get_object(&tx, &version)? else { continue };
                    let Ok(feed) = serde_json::from_value::<FeedObject>(obj.body.clone()) else { continue };
                    if obj.obj_type != OBJ_TYPE_FEED || feed.publisher == owner || obj.jwt.is_none() && feed.content.is_none() {
                        continue;
                    }
                    let files = crate::publish::file_parts(&feed);
                    let placeholder = FeedObject {
                        act: None,
                        meta: Default::default(),
                        content: None,
                        wraps: feed.wraps.clone().filter(|w| obj_type_of(w).as_deref() == Some(OBJ_TYPE_FEED)),
                        tags: vec![],
                        source: None,
                        link: None,
                        publication_category: None,
                        mentions: None,
                        ..feed
                    };
                    tx.execute(
                        "UPDATE objects SET body=?3, jwt=NULL WHERE obj_id=?1 AND owner=?2",
                        params![version, tx.owner, canonical(&placeholder.to_value())],
                    )?;
                    tx.execute("UPDATE feed_index SET text='', tags='[]' WHERE obj_id=?1 AND owner=?2", params![version, tx.owner])?;
                    let mut stmt = tx.prepare("SELECT obj_id FROM feed_index WHERE wraps=?1 AND owner=?2")?;
                    let wrappers = stmt.query_map(params![version, tx.owner], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
                    drop(stmt);
                    out.push((version, files, wrappers));
                }
                for file in out.iter().flat_map(|(_, files, _)| files) {
                    let used: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM objects WHERE owner=?2 AND obj_type=?3 AND instr(body, ?1)>0)
                           OR EXISTS(SELECT 1 FROM object_grants WHERE owner=?2 AND obj_id=?1)",
                        params![file, tx.owner, OBJ_TYPE_FEED],
                        |r| r.get(0),
                    )?;
                    if !used {
                        tx.execute("DELETE FROM objects WHERE obj_id=?1 AND owner=?2", params![file, tx.owner])?;
                    }
                }
                tx.commit()?;
                Ok(out)
            })
            .await?;
        if forgotten.is_empty() {
            return Ok(());
        }
        let client = self.store.buckets().await?;
        for (version, files, wrappers) in &forgotten {
            self.unbind_following(version).await?;
            for wrapper in wrappers {
                for (name, keys) in [(HOMESTATION_BUCKET_FOLLOWING_ENTRIES, vec![version.clone()]), (HOMESTATION_BUCKET_FOLLOWING, files.clone())] {
                    let bucket = self.bucket(name)?;
                    let wanted: Vec<String> = keys.iter().map(|k| format!("{wrapper}/{k}")).collect();
                    for key in self.bound_keys(&bucket, &format!("{wrapper}/")).await? {
                        if wanted.contains(&key) {
                            client.delete(&bucket, &key, None).await.map_err(bucket_err)?;
                        }
                    }
                }
            }
        }
        self.bump(&["reading", "candidates", "saved"]);
        Ok(())
    }

    /// Prepare everything a Feed Object fixes as content (wrapped object, media, cover).
    pub async fn prepare_resources(&self, obj_id: &str) -> HsResult<ResourceState> {
        let id = obj_id.to_string();
        let found = self
            .db
            .call(move |c| {
                let Some(feed) = crate::objects::get_feed(c, &id)? else { return Ok(None) };
                let withdrawn = match &feed.entry {
                    Some(entry) => crate::publish::get_head(c, entry)?.is_some_and(|h| h.state == HeadState::Withdrawn),
                    None => false,
                };
                Ok(Some((feed, withdrawn)))
            })
            .await?;
        let Some((feed, withdrawn)) = found else { return Ok(ResourceState::Unavailable) };
        if withdrawn && feed.publisher != self.cfg.owner {
            return Ok(ResourceState::Local);
        }
        let holders = self.holders_of(obj_id).await?;
        let following = self.following(&feed, normalize_obj_id(obj_id));
        if let Some(following) = &following {
            self.bind_following_object(obj_id, following).await;
        }
        let following = following.as_ref();
        let mut state = ResourceState::Local;
        if let Some(wrapped) = &feed.wraps {
            let wrapped = normalize_obj_id(wrapped);
            if obj_type_of(&wrapped).as_deref() == Some(OBJ_TYPE_FEED) {
                let held = self.ensure_object(&wrapped, &holders).await?;
                if held.is_missing() {
                    return Ok(held);
                }
                let inner_state = Box::pin(self.prepare_inner(&wrapped, &holders, following)).await?;
                state = state.worst(inner_state);
            } else {
                state = state.worst(self.prepare_file(&wrapped, &holders, following).await?);
            }
        }
        if let Some(content) = &feed.content {
            for media in &content.media {
                state = state.worst(self.prepare_file(&normalize_obj_id(&media.object), &holders, following).await?);
            }
            if let Some(cover) = &content.cover {
                let cover_state = self.prepare_file(&normalize_obj_id(cover), &holders, following).await?;
                if cover_state.is_missing() && state == ResourceState::Local {
                    state = ResourceState::Reachable;
                }
            }
        }
        if !state.is_missing() {
            self.retries.forget(&[normalize_obj_id(obj_id)]);
        }
        Ok(state)
    }

    /// A wrapped Feed Object (repost): its own parts, from its publisher or the wrapper's holders,
    /// kept under the wrapper (`<wrapper>/<inner>` in `following-entries`).
    async fn prepare_inner(&self, inner_id: &str, outer_holders: &[String], outer: Option<&Following>) -> HsResult<ResourceState> {
        let id = inner_id.to_string();
        let Some(inner) = self.db.call(move |c| crate::objects::get_feed(c, &id)).await? else { return Ok(ResourceState::Unavailable) };
        let following = outer.and_then(|outer| self.following(&inner, format!("{}/{inner_id}", outer.key)));
        if let Some(following) = &following {
            self.bind_following_object(inner_id, following).await;
        }
        let files = outer.map(|outer| Following { key: outer.key.clone(), origin: following.as_ref().map_or_else(|| outer.origin.clone(), |f| f.origin.clone()) });
        let mut holders = vec![inner.publisher.clone()];
        holders.extend(outer_holders.iter().cloned());
        holders.retain(|h| h != &self.cfg.owner);
        holders.dedup();
        if let Some(entry) = &inner.entry {
            let entry = entry.clone();
            let known = {
                let e = entry.clone();
                self.db.call(move |c| crate::publish::get_head(c, &e)).await?.is_some()
            };
            if !known {
                if let Err(e) = self.resolve_remote_entry(&entry).await {
                    log::debug!("entry {entry} unresolved: {e}");
                }
            }
        }
        let mut state = ResourceState::Local;
        for part in inner.content_parts() {
            if matches!(obj_type_of(&part).as_deref(), Some(OBJ_TYPE_FILE | OBJ_TYPE_DIR)) {
                state = state.worst(self.prepare_file(&part, &holders, files.as_ref()).await?);
            }
        }
        Ok(state)
    }

    /// File descriptors a card of the owner needs that the zone store has and no preparation
    /// brought in yet (Thread lists take objects unprepared, #928). Nothing is fetched.
    pub(crate) async fn load_card_files(&self, obj_id: &str) -> HsResult<()> {
        let id = obj_id.to_string();
        let missing = self
            .db
            .call(move |c| {
                let Some(feed) = crate::objects::get_feed(c, &id)? else { return Ok(vec![]) };
                let mut missing = Vec::new();
                for file in crate::publish::shown_parts(c, &feed)? {
                    if crate::publish::is_file(&file) && !has_object(c, &file)? {
                        missing.push(file);
                    }
                }
                Ok(missing)
            })
            .await?;
        for file in missing {
            if let Err(e) = crate::objects::load_local(&self.db, &self.store, &file).await {
                log::warn!("{file} of {obj_id} not loaded: {e}");
            }
        }
        Ok(())
    }

    /// Brings in the descriptor of a file the owner reads, if a Feed Object held here refers to
    /// it: from the zone store, or from whoever that object came from. `Forbidden` when none of
    /// them lets the owner have it.
    pub(crate) async fn load_referenced_file(&self, file_id: &str) -> HsResult<bool> {
        let id = normalize_obj_id(file_id);
        if !matches!(obj_type_of(&id).as_deref(), Some(OBJ_TYPE_FILE | OBJ_TYPE_DIR)) {
            return Ok(false);
        }
        let referencing = self.referencing(&id).await?;
        if referencing.is_empty() {
            return Ok(false);
        }
        let holders = self.holders_of_all(&referencing).await?;
        match self.ensure_object(&id, &holders).await? {
            ResourceState::Denied => Err(not_shared()),
            state => Ok(!state.is_missing()),
        }
    }

    async fn referencing(&self, file_id: &str) -> HsResult<Vec<(String, FeedObject)>> {
        let id = file_id.to_string();
        self.db
            .call(move |c| {
                let mut stmt = c.prepare("SELECT obj_id FROM objects WHERE obj_type=?1 AND instr(body, ?2)>0 AND owner=?3 LIMIT 8")?;
                let rows = stmt.query_map(params![OBJ_TYPE_FEED, id, c.owner], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
                let mut feeds = Vec::new();
                for row in rows {
                    if let Some(feed) = crate::objects::get_feed(c, &row)? {
                        feeds.push((row, feed));
                    }
                }
                Ok(feeds)
            })
            .await
    }

    async fn holders_of_all(&self, feeds: &[(String, FeedObject)]) -> HsResult<Vec<String>> {
        let mut holders = Vec::new();
        for (feed, _) in feeds {
            for h in self.holders_of(feed).await? {
                if !holders.contains(&h) {
                    holders.push(h);
                }
            }
        }
        Ok(holders)
    }

    /// Content of a file the owner is looking at but that was not prepared yet (e.g. a followed
    /// candidate): fetch the chunk from a publisher of an object referencing it, check, keep it
    /// in `following` under that object. `Forbidden` when no holder lets the owner have it.
    pub async fn fetch_content_on_demand(&self, file_id: &str) -> HsResult<Option<Vec<u8>>> {
        let id = normalize_obj_id(file_id);
        let id2 = id.clone();
        let Some(file) = self.db.call(move |c| get_object(c, &id2)).await? else { return Ok(None) };
        let Some(content) = file.body.get("content").and_then(Value::as_str).map(str::to_string) else { return Ok(None) };
        if !crate::objects::is_chunk_id(&content) {
            return Ok(None);
        }
        let referencing = self.referencing(&id).await?;
        let Some(following) = referencing.iter().find_map(|(feed_id, feed)| self.following(feed, feed_id.clone())) else { return Ok(None) };
        let holders = self.holders_of_all(&referencing).await?;
        let mut refusals = Refusals::new(&holders);
        for holder in holders {
            let data = match self.fetch_chunk_from(&holder, &content, self.cfg.max_prefetch_bytes).await {
                Ok(data) => data,
                Err(e) => {
                    refusals.heard(&e);
                    continue;
                }
            };
            self.store.put_fetched_chunk(&content, &data).await?;
            self.store.put_fetched_object(&id, &canonical(&file.body)).await?;
            let bucket = self.bucket(HOMESTATION_BUCKET_FOLLOWING)?;
            if let Err(e) = self.store.bind_prepared(&bucket, &format!("{}/{id}", following.key), &id, following.origin.clone()).await {
                log::warn!("fetched {id} not bound in {bucket}: {e}");
            }
            return Ok(Some(data));
        }
        match refusals.state() {
            ResourceState::Denied => Err(not_shared()),
            _ => Ok(None),
        }
    }

    pub async fn set_resource_state(&self, obj_id: &str, state: ResourceState) -> HsResult<()> {
        let id = obj_id.to_string();
        self.db
            .call(move |c| {
                c.execute("UPDATE reading SET resources=?2 WHERE obj_id=?1 AND owner=?3", params![id, state.as_str(), c.owner])?;
                c.execute(
                    "UPDATE candidates SET resources=?2, updated_at=?3 WHERE obj_id=?1 AND owner=?4",
                    params![id, state.as_str(), now_ms(), c.owner],
                )?;
                Ok(())
            })
            .await?;
        self.bump(&["reading", "candidates"]);
        Ok(())
    }

    pub async fn retry_resources(&self, obj_id: &str) -> HsResult<ResourceState> {
        let obj_id = normalize_obj_id(obj_id);
        self.set_resource_state(&obj_id, ResourceState::Preparing).await?;
        let state = self.prepare_resources(&obj_id).await.unwrap_or(ResourceState::Unavailable);
        self.set_resource_state(&obj_id, state).await?;
        Ok(state)
    }

    /// The body file of a long read and its pictures: a wrapped `cyfile` itself, or `index.md`
    /// and the files under `images/` of a wrapped `cydir` (P1).
    pub(crate) async fn article_parts(&self, wrapped: &str) -> HsResult<Option<(String, Vec<(String, String)>)>> {
        let wrapped = normalize_obj_id(wrapped);
        match obj_type_of(&wrapped).as_deref() {
            Some(OBJ_TYPE_FILE) => Ok(Some((wrapped, vec![]))),
            Some(OBJ_TYPE_DIR) => {
                let Some(entries) = self.dir_entries(&wrapped).await? else { return Ok(None) };
                let Some(index) = entries.iter().find(|(name, id)| name == crate::publish::ARTICLE_INDEX && id.starts_with(OBJ_TYPE_FILE)).map(|(_, id)| id.clone()) else {
                    return Ok(None);
                };
                let mut images = Vec::new();
                if let Some((_, folder)) = entries.iter().find(|(name, id)| name == crate::publish::ARTICLE_IMAGES && id.starts_with(OBJ_TYPE_DIR)) {
                    for (name, id) in self.dir_entries(folder).await?.unwrap_or_default() {
                        if id.starts_with(OBJ_TYPE_FILE) {
                            images.push((format!("{}/{name}", crate::publish::ARTICLE_IMAGES), id));
                        }
                    }
                }
                Ok(Some((index, images)))
            }
            _ => Ok(None),
        }
    }

    /// Names and ObjIds of a held DirObject, by name.
    async fn dir_entries(&self, dir_id: &str) -> HsResult<Option<Vec<(String, String)>>> {
        let Some(dir) = crate::objects::load_local(&self.db, &self.store, dir_id).await? else { return Ok(None) };
        let Ok(dir) = serde_json::from_value::<ndn_lib::DirObject>(dir.body) else { return Ok(None) };
        let mut entries = Vec::new();
        for (name, item) in dir.iter() {
            if let Ok((id, _)) = item.get_obj_id() {
                entries.push((name.clone(), id.to_string()));
            }
        }
        entries.sort();
        Ok(Some(entries))
    }

    /// Body of a long read for the Reader (§9.4): its Markdown, the body file, and for a
    /// `cydir` the pictures it references as `images/<name>`.
    pub async fn wrapped_body(&self, obj_id: &str) -> HsResult<Value> {
        let id = normalize_obj_id(obj_id);
        let id2 = id.clone();
        let feed = self.db.call(move |c| crate::objects::get_feed(c, &id2)).await?.ok_or_else(|| HsError::NotFound("no such object".into()))?;
        let Some(wrapped) = feed.wraps.as_deref().map(normalize_obj_id) else {
            return Ok(serde_json::json!({ "state": "unavailable", "reason": "not_wrapped" }));
        };
        let ready = match self.article_parts(&wrapped).await? {
            Some((index, _)) => self.text_of(&index).await?.is_some(),
            None => false,
        };
        if !ready {
            let state = self.prepare_resources(&id).await.unwrap_or(ResourceState::Unavailable);
            if state.is_missing() {
                let reason = if state == ResourceState::Denied { "not_shared" } else { "no_known_source" };
                return Ok(serde_json::json!({ "state": "unavailable", "reason": reason }));
            }
        }
        let Some((index, images)) = self.article_parts(&wrapped).await? else {
            return Ok(serde_json::json!({ "state": "unavailable", "reason": "no_known_source" }));
        };
        let file = crate::objects::load_local(&self.db, &self.store, &index).await?;
        match (self.text_of(&index).await?, file) {
            (Some(text), Some(file)) => {
                let mut body = serde_json::json!({ "state": "ready", "markdown": text, "file": file.body });
                if !images.is_empty() {
                    let mut map = serde_json::Map::new();
                    for (path, image) in images {
                        let lookup = image.clone();
                        let file = self.db.call(move |c| get_object(c, &lookup)).await?.map(|o| o.body);
                        map.insert(path, crate::projection::without_nulls(serde_json::json!({ "object": image, "file": file })));
                    }
                    body["images"] = Value::Object(map);
                }
                Ok(body)
            }
            (None, Some(_)) => Ok(serde_json::json!({ "state": "unavailable", "reason": "not_text" })),
            _ => Ok(serde_json::json!({ "state": "unavailable", "reason": "no_known_source" })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: Duration = Duration::from_secs(60);

    /// Seconds until `id` is due after failing at `now`.
    fn fail(retries: &Retries, id: &str, now: Instant) -> u64 {
        retries.failed(id, FIRST, now);
        retries.0.lock().unwrap()[id].due.duration_since(now).as_secs()
    }

    #[test]
    fn waits_double_up_to_an_hour() {
        let retries = Retries::default();
        let mut now = Instant::now();
        let mut waits = Vec::new();
        for _ in 0..40 {
            let wait = fail(&retries, "a", now);
            assert!(retries.waiting(now).contains("a"));
            now += Duration::from_secs(wait);
            assert!(retries.waiting(now).is_empty());
            waits.push(wait);
        }
        assert_eq!(waits[..8], [60, 120, 240, 480, 960, 1920, 3600, 3600]);
        assert_eq!(waits[39], 3600);
        retries.forget(&["a".into()]);
        assert_eq!(fail(&retries, "a", now), 60, "a success starts over");
    }

    #[test]
    fn only_due_failures_lengthen_the_wait() {
        let retries = Retries::default();
        let start = Instant::now();
        fail(&retries, "a", start);
        fail(&retries, "b", start);
        let later = start + Duration::from_secs(10);
        assert_eq!(fail(&retries, "a", later), 50);
        // Heard of the source, again and again: tried each time, still due when it was.
        for _ in 0..10 {
            retries.hurry(&["a".into(), "unknown".into()]);
            assert_eq!(retries.waiting(later), HashSet::from(["b".to_string()]));
            assert_eq!(fail(&retries, "a", later), 50);
            assert!(retries.waiting(later).contains("a"), "one early try each time");
        }
        // Due by itself: the second failure that counts, also when the source is heard of then.
        let due = start + FIRST;
        retries.hurry(&["a".into()]);
        assert_eq!(fail(&retries, "a", due), 120);
        assert_eq!(fail(&retries, "b", due), 120);
    }
}
