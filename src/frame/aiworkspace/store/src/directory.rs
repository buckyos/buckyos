//! The directory control's store side (目录控件 TODO §3.1–§3.5): the key upload tickets are signed with, what a
//! directory is for a caller (its members, or the folder it is mounted on), and the uploaders of a mounted directory.

use crate::docdb::db_err;
use crate::workspace::{Caller, CommitOpts, Workspace};
use aiworkspace_core::access::{Access, Cap};
use aiworkspace_core::model::*;
use aiworkspace_core::{read, Code, WsError, WsResult};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// HMAC-SHA256 (RFC 2104).
fn hmac(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let pad = |b: u8| k.iter().map(|x| x ^ b).collect::<Vec<u8>>();
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(message).finalize();
    Sha256::new().chain_update(pad(0x5c)).chain_update(inner).finalize().into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A directory as one caller sees it.
#[derive(Debug, Clone)]
pub struct DirView {
    pub entity_id: String,
    /// `/home/<owner>/…` when it is mounted on a folder.
    pub mount: Option<String>,
    pub members: Map<String, Value>,
    pub links: Map<String, Value>,
    pub meta: Value,
    pub timezone: String,
    pub revs: std::collections::BTreeMap<String, u64>,
    /// Who added what through the Workspace, of a mounted directory.
    pub mount_uploads: Map<String, Value>,
    pub owner: String,
    pub can_update: bool,
    pub can_append: bool,
    pub can_export: bool,
    /// The people whose ratings count here: the owner and the explicit members of the Workspace's groups (a `group:` or
    /// `contact:` member cannot be listed).
    pub people: BTreeSet<String>,
}

impl DirView {
    /// Who added `name` (`None`: nobody is recorded — older content, or a file the owner put in the folder in Files).
    pub fn added_by(&self, name: &str) -> Option<String> {
        if self.mount.is_some() {
            return self.mount_uploads.get(name).and_then(Value::as_str).map(str::to_string);
        }
        self.members.get(name).and_then(|m| m.get("added_by")).and_then(Value::as_str).map(str::to_string)
    }

    /// Whether `caller` may replace, rename or remove `name`: `update`, or `append` and it added it (§3.1).
    pub fn may_change(&self, caller: &Caller, name: &str) -> bool {
        self.can_update || (self.can_append && self.added_by(name).as_deref() == Some(caller.principal.as_str()))
    }

    /// Whether `caller` may add `name`: `append` (or `update`), and replacing what holds the name now is the caller's to
    /// do (§3.1).
    pub fn check_upload(&self, caller: &Caller, name: &str, replace: bool) -> WsResult<()> {
        aiworkspace_core::types::check_member_name(name)?;
        if !self.can_append {
            return Err(WsError::denied(format!("adding files to {} needs append", self.entity_id)));
        }
        let taken = self.members.contains_key(name) || self.mount_uploads.contains_key(name);
        if replace && taken && !self.may_change(caller, name) {
            return Err(WsError::denied(format!("{name} was added by someone else: replacing it needs update")).with_data(json!({ "name": name })));
        }
        Ok(())
    }
}

/// An uploaded FileObject to add to a directory under `name`.
pub struct DirUpload {
    pub name: String,
    pub object_id: String,
    pub link: Option<Value>,
}

impl Workspace {
    /// The key this Workspace signs its upload tickets with: made on first use and kept in `local_meta`, so a ticket
    /// outlives a restart of the service.
    fn upload_key(&mut self) -> WsResult<Vec<u8>> {
        let found: Option<String> = self.local.query_row("SELECT value FROM local_meta WHERE key = 'upload_key'", [], |r| r.get(0)).optional().map_err(db_err)?;
        if let Some(k) = found {
            return Ok(k.into_bytes());
        }
        let k = hex(&rand::random::<[u8; 32]>());
        self.local.execute("INSERT OR REPLACE INTO local_meta (key, value) VALUES ('upload_key', ?1)", params![k]).map_err(db_err)?;
        Ok(k.into_bytes())
    }

    /// The signature of `payload` under this Workspace's upload key.
    pub fn sign_upload(&mut self, payload: &str) -> WsResult<String> {
        Ok(hex(&hmac(&self.upload_key()?, payload.as_bytes())))
    }

    pub fn verify_upload(&mut self, payload: &str, signature: &str) -> WsResult<bool> {
        let want = self.sign_upload(payload)?;
        Ok(want.len() == signature.len() && want.bytes().zip(signature.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0)
    }

    /// The directory `entity_id` as `caller` sees it (read access required: otherwise not found).
    pub fn dir_view(&self, caller: &Caller, entity_id: &str) -> WsResult<DirView> {
        let access = self.require_ws_any(caller)?;
        let now = self.now();
        let ctx = self.ctx(&now);
        let e = read::readable_entity(&ctx, &access, entity_id)?;
        if e.type_id != TYPE_DIR || !e.alive() {
            return Err(WsError::not_found(format!("directory {entity_id} not found")));
        }
        let mount = match aiworkspace_core::types::dir_mount(&e) {
            Some(m) => Some(aiworkspace_core::types::mount_path(m)?),
            None => None,
        };
        let owner = self.owner()?.unwrap_or_default();
        let mut people: BTreeSet<String> = self.acl_data()?.members.iter().map(|m| &m.member).filter(|m| !m.starts_with("group:") && !m.starts_with("contact:")).cloned().collect();
        people.insert(owner.clone());
        Ok(DirView {
            entity_id: entity_id.to_string(),
            mount,
            members: e.payload.get("members").and_then(Value::as_object).cloned().unwrap_or_default(),
            links: e.payload.get("links").and_then(Value::as_object).cloned().unwrap_or_default(),
            meta: e.payload.get("meta").cloned().unwrap_or_default(),
            timezone: self.settings()?.0["timezone"].as_str().unwrap_or("UTC").into(),
            revs: e.key_revs.clone(),
            mount_uploads: e.payload.get("mount_uploads").and_then(Value::as_object).cloned().unwrap_or_default(),
            owner,
            can_update: access.can(&ctx, entity_id, Cap::Update)? && !aiworkspace_core::types::has_source(&e),
            can_export: access.can(&ctx, entity_id, Cap::Export)?,
            can_append: (access.can(&ctx, entity_id, Cap::Append)? || access.can(&ctx, entity_id, Cap::Update)?) && !aiworkspace_core::types::has_source(&e),
            people,
        })
    }

    /// Whether `caller` may take the file `object_id` of `entity_id` — a member of a directory, or an asset — into a work
    /// that leaves the Workspace (智能视频剪辑 A2): `read` and `export` there, and the object is what it holds now. The
    /// answer when not: `unreadable` (also what does not exist), `export`, `gone` (another object, or none, is there now),
    /// `private` (a restricted directory hands nothing on).
    pub fn usable_file(&self, caller: &Caller, entity_id: &str, object_id: &str) -> WsResult<Result<AssetInfo, &'static str>> {
        let access = self.require_ws_any(caller)?;
        let now = self.now();
        let ctx = self.ctx(&now);
        let Ok(e) = read::readable_entity(&ctx, &access, entity_id) else { return Ok(Err("unreadable")) };
        if !e.alive() {
            return Ok(Err("unreadable"));
        }
        let held = match e.type_id.as_str() {
            TYPE_DIR => e.payload.get("members").and_then(Value::as_object).is_some_and(|m| m.values().any(|f| f["object_id"] == object_id)),
            TYPE_ASSET => e.payload.get("object_id").and_then(Value::as_str) == Some(object_id),
            _ => false,
        };
        if !access.can(&ctx, entity_id, Cap::Export)? {
            return Ok(Err("export"));
        }
        if !held {
            return Ok(Err("gone"));
        }
        if self.private_asset(object_id)? {
            return Ok(Err("private"));
        }
        Ok(self.asset_info(object_id)?.ok_or("gone"))
    }

    /// The directory `caller` adds `name` to ([`DirView::check_upload`]).
    pub fn dir_for_upload(&self, caller: &Caller, entity_id: &str, name: &str, replace: bool) -> WsResult<DirView> {
        let view = self.dir_view(caller, entity_id)?;
        view.check_upload(caller, name, replace)?;
        Ok(view)
    }

    pub fn rated_files(&self, caller: &Caller, object: &str) -> WsResult<Vec<Value>> {
        let mut st = self.doc.prepare_cached("SELECT DISTINCT src_entity_id FROM refs WHERE dst_object_id=?1 AND kind='asset'").map_err(db_err)?;
        let mut out = Vec::new();
        for id in st.query_map([object], |r| r.get::<_,String>(0)).map_err(db_err)? {
            let id = id.map_err(db_err)?;
            if let Ok(view) = self.dir_view(caller,&id) {
                let names: Vec<_> = view.members.iter().filter_map(|(n,m)| (m["object_id"] == object).then_some(n)).collect();
                if !names.is_empty() { out.push(json!({"entity_id":id,"names":names})); }
            }
        }
        Ok(out)
    }

    /// Uploaded files as members of a directory, in one Commit (内核性能 H3): one answer each, a file that cannot be
    /// staged leaving the others alone. `Err` when the Commit was refused: none was added.
    pub fn finish_dir_uploads(&mut self, caller: &Caller, entity: &str, files: Vec<DirUpload>, limits: (u64, u64)) -> WsResult<Vec<WsResult<Value>>> {
        let before = self.ctx(&self.now()).entity(entity)?.ok_or_else(|| WsError::not_found("directory missing"))?;
        let (mut operations, mut answers) = (Vec::new(), Vec::new());
        for file in files {
            let mut staged = match self.stage_upload(caller, &file.object_id, limits.0, limits.1) {
                Ok(staged) => staged,
                Err(e) => {
                    answers.push(Err(e));
                    continue;
                }
            };
            operations.push(json!({"op":"dir.set_member", "entity_id":entity, "name":file.name,
                "member":{"kind":"file","object_id":file.object_id}, "expect":{"rev":before.key_rev(&format!("m:{}", file.name))}}));
            if let Some(link) = file.link {
                operations.push(json!({"op":"dir.link","entity_id":entity,"name":file.name,"link":link,"expect":{"rev":self.head_seq + 1}}));
            }
            staged["name"] = json!(file.name);
            answers.push(Ok(staged));
        }
        if operations.is_empty() {
            return Ok(answers);
        }
        let req = json!({"protocol_version":PROTOCOL_VERSION,"workspace_id":self.workspace_id,"epoch":self.epoch,
            "idempotency_key":crate::workspace::random_id("upload"),"operations":operations});
        let r = self.commit(&req, caller, &CommitOpts::default());
        if r["status"] != "accepted" {
            return Err(WsError::invalid_op("could not add file to directory").with_data(r));
        }
        Ok(answers)
    }

    /// Record (or forget, `by: None`) who added `name` to a mounted directory; `rename` moves a record to a new name.
    /// The service's own Commit, outside anyone's undo.
    pub fn record_mount_upload(&mut self, caller: &Caller, entity_id: &str, changes: &[(String, Option<String>)], link: Option<Value>, renamed: Option<(String, String)>) -> WsResult<()> {
        let owner = self.owner()?.unwrap_or_default();
        let (uploads, rev, links, revs) = {
            let now = self.now();
            let ctx = self.ctx(&now);
            let e = ctx.entity(entity_id)?.filter(|e| e.alive() && e.type_id == TYPE_DIR).ok_or_else(|| WsError::not_found(format!("directory {entity_id} not found")))?;
            if aiworkspace_core::types::dir_mount(&e).is_none() {
                return Err(WsError::invalid_op(format!("{entity_id} is not mounted")));
            }
            (e.payload.get("mount_uploads").and_then(Value::as_object).cloned().unwrap_or_default(), e.key_rev("mount_uploads"), e.payload.get("links").and_then(Value::as_object).cloned().unwrap_or_default(), e.key_revs)
        };
        let mut next = uploads.clone();
        for (name, by) in changes {
            match by {
                Some(by) => next.insert(name.clone(), json!(by)),
                None => next.remove(name),
            };
        }
        let mut operations = Vec::new();
        if next != uploads {
            operations.push(json!({"op":"entity.set_keys","entity_id":entity_id,"keys":[{"key":"mount_uploads","value":next,"expect":{"rev":rev}}]}));
        }
        let mut associate = |name: &str, value: &Value| {
            let rev = revs.get(&format!("m:{name}")).copied().unwrap_or(0);
            operations.push(json!({"op":"dir.link","entity_id":entity_id,"name":name,"link":value,"expect":{"rev":rev}}));
        };
        if let Some((from,to)) = renamed {
            for (name, value) in &links {
                if name == &from || name.starts_with(&format!("{from}/")) {
                    associate(name, &Value::Null);
                    associate(&format!("{to}{}", &name[from.len()..]), value);
                }
            }
        } else {
            for (name, _) in changes {
                if links.contains_key(name) || link.is_some() {
                    associate(name, link.as_ref().unwrap_or(&Value::Null));
                }
            }
        }
        if operations.is_empty() { return Ok(()); }
        let req = json!({ "protocol_version": aiworkspace_core::model::PROTOCOL_VERSION, "workspace_id": self.workspace_id, "epoch": self.epoch,
                          "idempotency_key": format!("mount-uploads/{}", crate::workspace::random_id("")), "message": "who added files to a mounted directory",
                          "operations": operations });
        let opts = CommitOpts { internal: true, authorize_as: Some(Access::full(&owner)), ..Default::default() };
        let r = self.commit(&req, caller, &opts);
        if r["status"] != json!("accepted") {
            return Err(WsError::new(Code::InvalidOperation, "the uploaders of the mounted directory were not recorded").with_data(r));
        }
        Ok(())
    }
}
