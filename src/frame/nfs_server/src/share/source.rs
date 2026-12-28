//! Shares of content that already is an immutable object of this Zone: one version of a
//! bucket key, or an object its caller brought in (design/nfs_server/nfs-bucket-design.md §5.2).
//!
//! The root must be a standard File or Dir made of Files and Dirs only, so the visitor's
//! reader serves every member; anything else is refused instead of being left out. Being able
//! to read objects in general is no reason to share one: the caller needs the binding or the
//! object itself.

use super::db::reason;
use super::snapshot::{base_mime, is_stored, ndn_err, PlanNode, SourcePlan, LISTED_FILES};
use crate::bucket::{caller_of, session_of, Session};
use crate::error::*;
use crate::ndm;
use crate::state::SharedState;
use crate::types::Locator;
use bucket_store::{BucketError, BucketId, BucketScope};
use named_store::NamedDataMgr;
use ndn_lib::{load_named_obj, DirObject, FileObject, ObjId, SimpleMapItem, OBJ_TYPE_FILE};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BucketSource {
    pub bucket_id: String,
    pub key: String,
    pub version: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectSource {
    pub obj_id: String,
}

/// Pictures shared together, in this order.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImagesSource {
    pub obj_ids: Vec<String>,
}

/// What a post holds; also keeps their numbers one digit, so that names sort in this order.
pub const MAX_IMAGES: usize = 9;

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum ShareSource {
    Path(Locator),
    Bucket(BucketSource),
    Object(ObjectSource),
    Images(ImagesSource),
}

impl ShareSource {
    pub fn parse(v: &Value) -> NfsResult<ShareSource> {
        let bad = |e: serde_json::Error| invalid(format!("bad share source: {e}"));
        if v.get("bucket_id").is_some() {
            return Ok(ShareSource::Bucket(serde_json::from_value(v.clone()).map_err(bad)?));
        }
        if v.get("obj_id").is_some() {
            return Ok(ShareSource::Object(serde_json::from_value(v.clone()).map_err(bad)?));
        }
        if v.get("obj_ids").is_some() {
            let images: ImagesSource = serde_json::from_value(v.clone()).map_err(bad)?;
            if !(1..=MAX_IMAGES).contains(&images.obj_ids.len()) {
                return Err(reason(ErrorCode::InvalidArgument, "image_count", format!("share 1 to {MAX_IMAGES} images at a time"))
                    .with("max", json!(MAX_IMAGES)));
            }
            return Ok(ShareSource::Images(images));
        }
        Ok(ShareSource::Path(serde_json::from_value(v.clone()).map_err(bad)?))
    }

    /// `source_kind` of a stored operation.
    pub fn kind(&self) -> &'static str {
        match self {
            ShareSource::Path(_) => "path",
            ShareSource::Bucket(_) => "bucket",
            ShareSource::Object(_) => "object",
            ShareSource::Images(_) => "images",
        }
    }
}

pub const OBJECT_SOURCE: &str = "object:";

fn not_yours() -> NfsError {
    reason(ErrorCode::PermissionDenied, "source_not_shareable", "this content is not the caller's to share")
}

fn unsupported(path: &str, what: &str) -> NfsError {
    let at = if path.is_empty() { "the content".to_string() } else { format!("'{path}'") };
    reason(ErrorCode::Unsupported, "unsupported_content", format!("{at} cannot be shared: {what}")).with("path", json!(path))
}

fn unavailable(path: &str) -> NfsError {
    reason(ErrorCode::NotFound, "content_unavailable", format!("content of '{path}' is not stored in this Zone")).with("path", json!(path))
}

/// The apps whose content the request may offer: `None` = everything of the user, who asks
/// on a page of the system.
fn apps_of(session: &Session, source_app: Option<&str>) -> Option<Vec<String>> {
    let app_id = |target: &str| target.strip_prefix("app:").and_then(|i| i.split('@').next()).map(String::from);
    match (source_app, session) {
        (Some(app), _) => Some(app_id(app).into_iter().collect()),
        (None, Session::User { app, .. }) if app.starts_with("app:") => Some(app_id(app).into_iter().collect()),
        (None, Session::Agent { agent, app, .. }) => Some(app_id(app).into_iter().chain([agent.clone()]).collect()),
        _ => None,
    }
}

/// Which NDM holdings vouch for an object: the App a system page asks for, or the session's own.
fn holder(session: &Session, owner: &str, source_app: Option<&str>) -> Option<ndm::Principal> {
    let of = |user: &str, target: &str| ndm::Principal::new(user.into(), String::new(), target.into(), None);
    match (source_app, session) {
        (Some(app), _) => Some(of(owner, app)),
        (None, Session::User { user, app, .. }) => Some(of(user, app)),
        (None, Session::Agent { subject, app, .. } | Session::Service { subject, app, .. }) => Some(of(subject, app)),
        _ => None,
    }
}

/// Proves that `source` is the caller's to share and returns its root object. `source_app`
/// (`app:<instance>`) is the App a system page acts for.
pub async fn object_root(
    state: &SharedState,
    owner: &str,
    source_app: Option<&str>,
    bearer: Option<&str>,
    source: &ShareSource,
) -> NfsResult<ObjId> {
    let bucket_err = |e: BucketError| match e {
        BucketError::PermissionDenied(_) | BucketError::BucketNotFound(_) => not_yours(),
        BucketError::NoSuchKey(_) => reason(ErrorCode::Stale, "source_changed", "this version is no longer in the bucket"),
        BucketError::InvalidArgument(m) | BucketError::InvalidKey(m) => invalid(m),
        e => internal(format!("bucket: {e}")),
    };
    let session = session_of(state, bearer).await.map_err(bucket_err)?;
    let apps = apps_of(&session, source_app);
    let buckets = state.buckets.store(state).await.map_err(bucket_err)?;
    match source {
        ShareSource::Path(_) | ShareSource::Images(_) => Err(internal("this source has no object root")),
        ShareSource::Bucket(b) => {
            let id: BucketId = b.bucket_id.parse().map_err(bucket_err)?;
            let info = buckets.bucket(&id).map_err(bucket_err)?;
            if info.scope != BucketScope::User || info.owner != owner || apps.is_some_and(|apps| !apps.contains(&info.appid)) {
                return Err(not_yours());
            }
            let caller = caller_of(state, &session, None).await;
            let binding = buckets.get(&id, &caller, &b.key, Some(b.version)).await.map_err(bucket_err)?;
            if binding.expires_at.is_some_and(|t| t <= bucket_store::now_ms()) {
                return Err(bucket_err(BucketError::NoSuchKey(b.key.clone())));
            }
            binding.obj_id.as_deref().and_then(|o| ObjId::new(o).ok()).ok_or_else(|| internal("binding without an object"))
        }
        ShareSource::Object(o) => {
            let id = ObjId::new(&o.obj_id).map_err(|_| invalid("invalid obj_id"))?;
            if holder(&session, owner, source_app).is_some_and(|p| ndm::holds(state, &p, &id.to_string())) {
                return Ok(id);
            }
            for info in buckets.list_buckets(Some(owner), None, Some(BucketScope::User)).map_err(bucket_err)? {
                let of_caller = apps.as_ref().is_none_or(|apps| apps.contains(&info.appid));
                if of_caller && buckets.ndn_bound_in(&info.bucket_id, &id).map_err(bucket_err)? {
                    return Ok(id);
                }
            }
            Err(not_yours())
        }
    }
}

struct Members<'a> {
    store: &'a NamedDataMgr,
    max_total: u64,
    max_items: u64,
    total: u64,
    files: u64,
    dirs: u64,
    listed: Vec<Value>,
}

impl Members<'_> {
    fn file(&mut self, path: &str, file: &FileObject) -> NfsResult<()> {
        match ObjId::new(&file.content) {
            Ok(c) if c.is_chunk() || c.is_chunk_list() => {}
            _ => return Err(unsupported(path, "it is not a file with stored content")),
        }
        self.total += file.size;
        self.files += 1;
        if !path.is_empty() && self.listed.len() < LISTED_FILES {
            self.listed.push(json!({"path": path, "size": file.size}));
        }
        self.check()
    }

    fn check(&self) -> NfsResult<()> {
        if self.total > self.max_total {
            return Err(reason(ErrorCode::QuotaExceeded, "too_large", format!("share exceeds {} bytes", self.max_total)));
        }
        if self.files.max(self.dirs) > self.max_items {
            return Err(reason(ErrorCode::QuotaExceeded, "too_many_items", format!("share exceeds {} items", self.max_items)));
        }
        Ok(())
    }

    async fn load<T: serde::de::DeserializeOwned>(&self, path: &str, id: &ObjId) -> NfsResult<T> {
        let body = self.store.get_object(id).await.map_err(|_| unavailable(path))?;
        load_named_obj(&body).map_err(ndn_err)
    }

    async fn dir(&mut self, root: &DirObject) -> NfsResult<()> {
        let mut pending = Vec::new();
        self.entries("", root, &mut pending).await?;
        while let Some((path, id)) = pending.pop() {
            let dir: DirObject = self.load(&path, &id).await?;
            self.entries(&format!("{path}/"), &dir, &mut pending).await?;
        }
        Ok(())
    }

    async fn entries(&mut self, prefix: &str, dir: &DirObject, pending: &mut Vec<(String, ObjId)>) -> NfsResult<()> {
        for (name, item) in dir.iter() {
            let path = format!("{prefix}{name}");
            match item {
                SimpleMapItem::Object(t, v) if t == OBJ_TYPE_FILE => {
                    let file: FileObject = serde_json::from_value(v.clone())?;
                    self.file(&path, &file)?;
                }
                SimpleMapItem::ObjId(id) if id.is_file_object() => {
                    let file: FileObject = self.load(&path, id).await?;
                    self.file(&path, &file)?;
                }
                SimpleMapItem::ObjId(id) if id.is_dir_object() => {
                    self.dirs += 1;
                    self.check()?;
                    pending.push((path, id.clone()));
                }
                other => return Err(unsupported(&path, &format!("'{}' objects have no reader in shared links yet", other.get_obj_type()))),
            }
        }
        Ok(())
    }
}

/// What a visitor would get from `root`: every member checked, nothing left out.
pub async fn plan_object(state: &SharedState, root: ObjId, fallback_name: &str) -> NfsResult<SourcePlan> {
    let cfg = &state.config.share;
    let store = state.share.store(&state.config).await?;
    let mut members =
        Members { store, max_total: cfg.max_total_size, max_items: cfg.max_items, total: 0, files: 0, dirs: 0, listed: Vec::new() };
    let root_id = root.to_string();
    let (kind, name, mime) = if root.is_file_object() {
        let file: FileObject = members.load("", &root).await?;
        members.file("", &file)?;
        let mime = file.meta.get("mime").and_then(Value::as_str).map(String::from).unwrap_or_else(|| base_mime(&file.name));
        ("file", file.name.clone(), Some(mime))
    } else if root.is_dir_object() {
        let dir: DirObject = members.load("", &root).await?;
        members.dir(&dir).await?;
        ("dir", dir.name.clone(), None)
    } else {
        return Err(unsupported("", &format!("'{}' objects have no reader in shared links yet", root.obj_type)));
    };
    if !is_stored(store, &root_id).await {
        return Err(unavailable(""));
    }
    let name = [name.as_str(), fallback_name].into_iter().find(|n| !n.is_empty()).unwrap_or("share").to_string();
    Ok(SourcePlan {
        source_path: format!("{OBJECT_SOURCE}{root_id}"),
        name,
        kind,
        mime,
        total_size: members.total,
        item_count: members.files,
        excluded: Vec::new(),
        files: members.listed,
        mtime: 0,
        fingerprint: hex::encode(&Sha256::digest(root_id.as_bytes())[..12]),
        root: PlanNode::Stored(root),
        images: Vec::new(),
    })
}

/// The media type of pictures shared together: a folder with nothing else in it.
pub const IMAGES_MIME: &str = "image/*";

/// Pictures shared together become one folder of them, so that one share keeps and ends them all. An error
/// says which one it is about (`index`, from 0); none is left out. A single one is shared as itself.
pub async fn plan_images(
    state: &SharedState,
    owner: &str,
    source_app: Option<&str>,
    bearer: Option<&str>,
    source: &ImagesSource,
) -> NfsResult<SourcePlan> {
    let mut images = Vec::new();
    let mut files = Vec::new();
    let mut dir = DirObject::new(None);
    for (index, obj_id) in source.obj_ids.iter().enumerate() {
        let at = |e: NfsError| e.with("index", json!(index));
        let one = ShareSource::Object(ObjectSource { obj_id: obj_id.clone() });
        let id = object_root(state, owner, source_app, bearer, &one).await.map_err(at)?;
        let image = plan_object(state, id.clone(), "").await.map_err(at)?;
        if !image.mime.as_deref().is_some_and(|m| m.starts_with("image/")) {
            return Err(at(reason(ErrorCode::Unsupported, "not_an_image", format!("'{}' is not an image", image.name))));
        }
        if source.obj_ids.len() == 1 {
            return Ok(image);
        }
        let member = format!("{}-{}", index + 1, image.name.replace(|c: char| c.is_control() || "/\\".contains(c), "_"));
        dir.total_size += image.total_size;
        dir.file_size += image.total_size;
        dir.file_count += 1;
        files.push(json!({"path": member, "size": image.total_size}));
        images.push(json!({"obj_id": obj_id, "name": image.name, "mime": image.mime, "size": image.total_size}));
        dir.object_map.insert(member, SimpleMapItem::ObjId(id));
    }
    let root_id = dir.gen_obj_id().map_err(ndn_err)?.0.to_string();
    Ok(SourcePlan {
        source_path: format!("{OBJECT_SOURCE}{root_id}"),
        name: images[0]["name"].as_str().unwrap_or_default().to_string(),
        kind: "images",
        mime: Some(IMAGES_MIME.into()),
        total_size: dir.total_size,
        item_count: dir.file_count,
        excluded: Vec::new(),
        files,
        mtime: 0,
        fingerprint: hex::encode(&Sha256::digest(root_id.as_bytes())[..12]),
        root: PlanNode::Images(Box::new(dir)),
        images,
    })
}
