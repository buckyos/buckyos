//! Write operations (NFSP §5.3/§5.5): mkdir, move, delete, bind_ref, unlink,
//! open_write / commit_file, probe, meta, grant/revoke.
//!
//! All container structure writes take an optional opaque `expected_revision`
//! (CAS). File content writes go through the lease manager. Bypass writers
//! (server-local processes) are detected at commit via the (size, mtime)
//! snapshot taken at open_write (nfs_server.md §4.2: 劝告性租约, 显式冲突).

use crate::access::{denied, host_audit, host_unsupported, is_host};
use crate::acl::{Actor, Level, HOST_ROOT};
use crate::error::*;
use crate::fsutil::*;
use crate::handle::native_entry_ref;
use crate::namespace::{canonical_path, current_zone_cyfs_path, Node};
use crate::state::AppState;
use crate::types::{Locator, WireRef};
use crate::watch::ContainerKey;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

impl AppState {
    // ---------- helpers ----------

    /// Resolves the parent directory for a write op from `at` or args.parent_ref;
    /// the actor must be able to write into it.
    fn parent_dir(&self, actor: &Actor, at: Option<&Locator>, args: &Value) -> NfsResult<Node> {
        self.parent_dir_min(actor, at, args, Level::Write)
    }

    fn parent_dir_min(&self, actor: &Actor, at: Option<&Locator>, args: &Value, min: Level) -> NfsResult<Node> {
        let node = if args.get("parent_ref").map(|v| !v.is_null()).unwrap_or(false) {
            let r: WireRef = serde_json::from_value(args["parent_ref"].clone())
                .map_err(|_| invalid("bad parent_ref"))?;
            self.resolve_ref_for(actor, &r, Level::Traverse, "write")?
        } else if let Some(at) = at {
            self.resolve_for(actor, at, Level::Traverse, "write")?
        } else {
            return Err(invalid("missing parent (at or parent_ref)"));
        };
        match &node {
            Node::Root => Err(NfsError::new(
                ErrorCode::PermissionDenied,
                "the namespace root is read-only (export roots are static config)",
            )),
            Node::Native { meta, .. } if meta.kind == "dir" => {
                self.require(actor, &node, min, "write")?;
                Ok(node)
            }
            Node::Native { .. } => Err(invalid("parent is not a directory")),
            _ => Err(invalid("parent must be a native directory")),
        }
    }

    /// The parent of a `delete` when it is a projected bucket directory.
    pub fn projection_parent(&self, actor: &Actor, at: Option<&Locator>, args: &Value) -> Option<Box<crate::bucket::projection::Projection>> {
        let node = if args.get("parent_ref").map(|v| !v.is_null()).unwrap_or(false) {
            let r: WireRef = serde_json::from_value(args["parent_ref"].clone()).ok()?;
            self.resolve_ref_for(actor, &r, Level::Traverse, "write").ok()?
        } else {
            self.resolve_for(actor, at?, Level::Traverse, "write").ok()?
        };
        match node {
            Node::Projection(p) if !p.is_file() => Some(p),
            _ => None,
        }
    }

    fn dir_parts(&self, node: &Node) -> NfsResult<(String, String, PathBuf)> {
        match node {
            Node::Native { root, rel, .. } if root == HOST_ROOT => {
                let cfg = self.config.root(root).ok_or_else(|| stale("root gone"))?;
                match host_join(&cfg.path, rel) {
                    Some(full) if !full.as_os_str().is_empty() => Ok((root.clone(), rel.clone(), full)),
                    _ => Err(NfsError::new(ErrorCode::Unsupported, "the drive list is read-only")),
                }
            }
            Node::Native { root, rel, .. } => {
                let cfg = self.config.root(root).ok_or_else(|| stale("root gone"))?;
                Ok((root.clone(), rel.clone(), join_root(&cfg.path, rel)))
            }
            _ => Err(invalid("not a native node")),
        }
    }

    /// What sits where a directory is wanted: a folder (a connected mount counts), something else, or nothing.
    fn dir_at(&self, root: &str, rel: &str, full: &Path) -> Option<bool> {
        if root == HOST_ROOT {
            return std::fs::metadata(full).ok().map(|m| m.is_dir());
        }
        self.dfs_meta(root, rel, full).ok().map(|m| m.kind == "dir")
    }

    fn check_dir_cas(&self, key: &ContainerKey, expected: Option<&str>) -> NfsResult<()> {
        if let Some(exp) = expected {
            let cur = self.revisions.current(key);
            if exp != cur {
                return Err(rev_mismatch(exp, &cur));
            }
        }
        Ok(())
    }

    /// Bumps a dir's revision and emits container_changed. Returns the revision.
    pub(crate) fn bump_dir(&self, node: &Node, reason: &str, hint: Option<Value>) -> String {
        let key = match node.container_key() {
            Some(k) => k,
            None => return String::new(),
        };
        let revision = self.revisions.bump(&key);
        if is_host(node) {
            return revision;
        }
        self.bus.emit_container_changed(
            &key,
            json!(self.node_ref(node)),
            "dir",
            &revision,
            reason,
            hint,
        );
        revision
    }

    /// Saving over an existing file needs `write` on that file (a per-file
    /// grant is enough); creating one needs `write` on the directory.
    fn require_file_write(&self, actor: &Actor, root: &str, rel: &str, target_rel: &str, exists: bool) -> NfsResult<()> {
        let ok = if exists {
            self.acls.level(actor, root, target_rel) >= Level::Write
        } else {
            self.acls.level(actor, root, rel) >= Level::Write && self.acls.level(actor, root, target_rel) >= Level::Write
        };
        if ok {
            Ok(())
        } else {
            Err(denied("write", actor))
        }
    }

    /// A path that did not exist may still carry records of an item removed
    /// outside the protocol; a new item there must not inherit them.
    fn clear_stale_acls(&self, root: &str, rel: &str) -> NfsResult<()> {
        if root == HOST_ROOT {
            return Ok(());
        }
        self.acls.delete_subtree(&self.db, root, rel)
    }

    /// Checks that `name` does not collide with a virtual binding in this dir.
    pub(crate) fn check_no_binding(&self, parent: &Node, name: &str) -> NfsResult<()> {
        if let Node::Native { anchored: Some(e), .. } = parent {
            for b in self.db.bindings_by_parent(e.node_id)? {
                if b.name == name {
                    return Err(NfsError::new(
                        ErrorCode::NamespaceConflict,
                        format!("'{}' is a reference entry; unlink it first", name),
                    ));
                }
            }
        }
        Ok(())
    }

    // ---------- mkdir ----------

    pub fn op_mkdir(&self, actor: &Actor, at: Option<&Locator>, args: &Value) -> NfsResult<Value> {
        // Path form: mkdir -p along the whole path (idempotent, no CAS).
        let has_path = at.map(|l| l.r#ref.is_none() && (l.path.is_some() || l.uri.is_some()))
            .unwrap_or(false);
        if has_path && args.get("name").is_none() {
            return self.mkdir_path(actor, at.unwrap());
        }
        // Ref form: single child under parent, optional CAS.
        let parent = self.parent_dir(actor, at, args)?;
        let name = args["name"].as_str().ok_or_else(|| invalid("mkdir requires name"))?;
        validate_name(name)?;
        self.check_dir_cas(
            &parent.container_key().unwrap(),
            args["expected_revision"].as_str(),
        )?;
        self.check_no_binding(&parent, name)?;
        let (root, rel, full) = self.dir_parts(&parent)?;
        let target = full.join(name);
        let child_rel = rel_join(&rel, name);
        let existed = match self.dir_at(&root, &child_rel, &target) {
            Some(true) => true,
            Some(false) => {
                return Err(NfsError::new(
                    ErrorCode::NamespaceConflict,
                    format!("a non-directory named '{}' exists", name),
                ))
            }
            None => {
                if root != HOST_ROOT {
                    check_new_name(name, &r7_siblings(&full)?, None)?;
                }
                std::fs::create_dir(&target)?;
                self.clear_stale_acls(&root, &child_rel)?;
                false
            }
        };
        let revision = if existed {
            self.revisions.current(&parent.container_key().unwrap())
        } else {
            self.bump_dir(&parent, "entries_changed", Some(json!({"added":[name]})))
        };
        if root == HOST_ROOT && !existed {
            host_audit(actor, "mkdir", format_args!("path=/{}", child_rel));
        }
        let node = self.resolve_native(&root, &child_rel)?;
        Ok(json!({"ref": self.node_ref(&node), "existed": existed, "revision": revision}))
    }

    fn mkdir_path(&self, actor: &Actor, at: &Locator) -> NfsResult<Value> {
        let host = at.uri.is_none() && at.realm.as_deref() == Some("host");
        let path = if let Some(path) = &at.path {
            path.clone()
        } else if let Some(uri) = &at.uri {
            current_zone_cyfs_path(uri)?.ok_or_else(|| {
                invalid("mkdir path form requires a current-Zone CYFS path")
            })?
        } else {
            return Err(invalid("mkdir path form requires a current-Zone CYFS path"));
        };
        let rel_all = normalize_rel(&path)?;
        let (root_id, rel) = if host {
            self.precheck_host(actor)?;
            if rel_all.is_empty() {
                return Err(invalid("cannot mkdir the computer root"));
            }
            (HOST_ROOT.to_string(), rel_all.clone())
        } else {
            let (r, rest) = rel_all.split_once('/').unwrap_or((&rel_all, ""));
            if r.is_empty() {
                return Err(invalid("cannot mkdir the namespace root"));
            }
            if r == HOST_ROOT {
                return Err(not_found(format!("export root '{}' not found", r)));
            }
            (r.to_string(), rest.to_string())
        };
        if self.acls.level(actor, &root_id, &rel) < Level::Traverse {
            return Err(denied("write", actor));
        }
        let root = self
            .config
            .root(&root_id)
            .ok_or_else(|| not_found(format!("export root '{}' not found", root_id)))?;
        let mut existed = true;
        if !rel.is_empty() {
            let mut cur = String::new();
            for seg in rel.split('/') {
                let next = rel_join(&cur, seg);
                let p = join_root(&root.path, &next);
                match self.dir_at(&root_id, &next, &p) {
                    Some(true) => {}
                    Some(false) => {
                        return Err(NfsError::new(
                            ErrorCode::NamespaceConflict,
                            format!("a non-directory exists at '{}'", next),
                        ))
                    }
                    None => {
                        if self.acls.level(actor, &root_id, &cur) < Level::Write {
                            return Err(denied("write", actor));
                        }
                        if !host {
                            check_new_name(seg, &r7_siblings(&join_root(&root.path, &cur))?, None)?;
                        }
                        if !create_dir_racing(&p, &next)? {
                            cur = next;
                            continue;
                        }
                        self.clear_stale_acls(&root_id, &next)?;
                        existed = false;
                        if host {
                            host_audit(actor, "mkdir", format_args!("path=/{}", next));
                        }
                        let parent = self.resolve_native(&root_id, &cur)?;
                        self.bump_dir(&parent, "entries_changed", Some(json!({"added":[seg]})));
                    }
                }
                cur = next;
            }
        }
        let node = self.resolve_native(&root_id, &rel)?;
        Ok(json!({"ref": self.node_ref(&node), "existed": existed}))
    }

    // ---------- move ----------

    pub fn op_move(&self, actor: &Actor, args: &Value) -> NfsResult<Value> {
        let from = args.get("from").ok_or_else(|| invalid("move requires from"))?;
        let to = args.get("to").ok_or_else(|| invalid("move requires to"))?;
        let from_parent = self.parent_dir(actor, None, from)?;
        let to_parent = self.parent_dir(actor, None, to)?;
        let from_name =
            from["name"].as_str().ok_or_else(|| invalid("move.from requires name"))?;
        let to_name = to["name"].as_str().ok_or_else(|| invalid("move.to requires name"))?;
        validate_name(to_name)?;
        // 跨目录双 revision CAS (Ops_v3 §3.5).
        self.check_dir_cas(
            &from_parent.container_key().unwrap(),
            args["expected_from_revision"].as_str(),
        )?;
        if from_parent.container_key() != to_parent.container_key() {
            self.check_dir_cas(
                &to_parent.container_key().unwrap(),
                args["expected_to_revision"].as_str(),
            )?;
        }
        let (from_root, from_rel, from_full) = self.dir_parts(&from_parent)?;
        let (to_root, to_rel, to_full) = self.dir_parts(&to_parent)?;
        validate_name(from_name)?;
        let host = from_root == HOST_ROOT;
        if host != (to_root == HOST_ROOT) {
            return Err(NfsError::new(ErrorCode::Unsupported, "moving between this computer and the Zone is a copy followed by a delete")
                .with("reason", json!("cross_realm")));
        }
        let src_rel = rel_join(&from_rel, from_name);
        let dst_rel = rel_join(&to_rel, to_name);
        if from_root == to_root && src_rel == dst_rel {
            return Err(invalid("source and destination are the same"));
        }
        self.require_subtree(actor, &from_root, &src_rel, Level::Write, "write")?;
        let src = from_full.join(from_name);
        let dst = to_full.join(to_name);
        let src_meta = std::fs::symlink_metadata(&src)
            .map_err(|_| not_found(format!("'{}' not found", from_name)))?;
        // Moving a dir into its own subtree is a cycle in the strict tree.
        if src_meta.is_dir()
            && from_root == to_root
            && (dst_rel == src_rel || dst_rel.starts_with(&format!("{}/", src_rel)))
        {
            return Err(invalid("cannot move a directory into itself"));
        }
        if std::fs::symlink_metadata(&dst).is_ok() {
            return Err(NfsError::new(
                ErrorCode::TargetMismatch,
                format!("destination '{}' already exists", to_name),
            ));
        }
        if !host && self.mounts.covering(&to_root, &to_rel).is_some() && self.mounts.holds_under(&from_root, &src_rel) {
            return Err(NfsError::new(ErrorCode::Unsupported, "a mount cannot be moved into a mounted folder").with("reason", json!("mount_nested")));
        }
        if !host {
            let renaming_in_place = from_parent.container_key() == to_parent.container_key();
            check_new_name(to_name, &r7_siblings(&to_full)?, renaming_in_place.then_some(from_name))?;
        }
        self.check_no_binding(&to_parent, to_name)?;
        self.clear_stale_acls(&to_root, &dst_rel)?;
        std::fs::rename(&src, &dst).map_err(|e| {
            if e.kind() == std::io::ErrorKind::CrossesDevices {
                NfsError::new(ErrorCode::Unsupported, "the destination is on another disk; copy it instead")
                    .with("reason", json!("cross_device"))
            } else {
                NfsError::from(e).ctx("move")
            }
        })?;
        if host {
            host_audit(actor, "move", format_args!("from=/{} to=/{}", src_rel, dst_rel));
        } else {
            // Anchors and the content cache follow the move (meta/LiveRefs survive).
            self.db.anchors_move_prefix(&from_root, &src_rel, &to_root, &dst_rel)?;
            self.db.content_index_move_prefix(&from_root, &src_rel, &to_root, &dst_rel)?;
            self.acls.move_prefix(&self.db, &from_root, &src_rel, &to_root, &dst_rel)?;
            self.mounts.move_prefix(&self.db, &from_root, &src_rel, &to_root, &dst_rel)?;
        }
        let from_revision =
            self.bump_dir(&from_parent, "entries_changed", Some(json!({"removed":[from_name]})));
        let to_revision = if from_parent.container_key() == to_parent.container_key() {
            from_revision.clone()
        } else {
            self.bump_dir(&to_parent, "entries_changed", Some(json!({"added":[to_name]})))
        };
        Ok(json!({"from_revision": from_revision, "to_revision": to_revision}))
    }

    // ---------- delete / unlink ----------

    pub fn op_delete(&self, actor: &Actor, at: Option<&Locator>, args: &Value) -> NfsResult<Value> {
        let parent = self.parent_dir(actor, at, args)?;
        let name = args["name"].as_str().ok_or_else(|| invalid("delete requires name"))?;
        validate_name(name)?;
        let recursive = args["recursive"].as_bool().unwrap_or(false);
        self.check_dir_cas(
            &parent.container_key().unwrap(),
            args["expected_revision"].as_str(),
        )?;
        let (root, rel, full) = self.dir_parts(&parent)?;
        let target = full.join(name);
        let target_rel = rel_join(&rel, name);
        self.require_subtree(actor, &root, &target_rel, Level::Write, "write")?;
        if let Some(record) = self.mounts.get(&root, &target_rel).filter(|_| root != HOST_ROOT) {
            self.mount_detach(&record, true)?;
            self.db.anchors_delete_subtree(&root, &target_rel)?;
            self.acls.delete_subtree(&self.db, &root, &target_rel)?;
            log::info!("mount-audit user={} op=remove path=/{}/{} target={}", actor.label(), root, target_rel, record.target);
            let revision = self.bump_dir(&parent, "entries_changed", Some(json!({"removed":[name]})));
            return Ok(json!({ "revision": revision, "unmounted": record.id }));
        }
        let meta = match std::fs::symlink_metadata(&target) {
            Ok(m) => m,
            Err(_) => {
                // Not a native entry: a reference entry must use unlink (§5.3).
                if let Node::Native { anchored: Some(e), .. } = &parent {
                    if self
                        .db
                        .bindings_by_parent(e.node_id)?
                        .iter()
                        .any(|b| b.name == name)
                    {
                        return Err(invalid(format!(
                            "'{}' is a reference entry; use unlink, not delete",
                            name
                        )));
                    }
                }
                return Err(not_found(format!("'{}' not found", name)));
            }
        };
        if meta.is_dir() {
            if !recursive {
                let empty = std::fs::read_dir(&target)?.next().is_none();
                if !empty {
                    return Err(NfsError::new(
                        ErrorCode::NotEmpty,
                        format!("directory '{}' is not empty (pass recursive:true)", name),
                    ));
                }
                std::fs::remove_dir(&target)?;
            } else {
                std::fs::remove_dir_all(&target)?;
            }
        } else {
            std::fs::remove_file(&target)?;
        }
        if root == HOST_ROOT {
            host_audit(actor, "delete", format_args!("path=/{} recursive={}", target_rel, recursive));
        } else {
            // Destroyed natives: anchors marked deleted, inbound references go stale.
            self.db.anchors_delete_subtree(&root, &target_rel)?;
            self.acls.delete_subtree(&self.db, &root, &target_rel)?;
            self.mounts_deleted_under(&root, &target_rel)?;
        }
        let revision =
            self.bump_dir(&parent, "entries_changed", Some(json!({"removed":[name]})));
        Ok(json!({ "revision": revision }))
    }

    pub fn op_bind_ref(&self, actor: &Actor, args: &Value) -> NfsResult<Value> {
        let parent = self.parent_dir(actor, None, args)?;
        if is_host(&parent) {
            return Err(host_unsupported("A reference entry"));
        }
        let name = args["name"].as_str().ok_or_else(|| invalid("bind_ref requires name"))?;
        validate_name(name)?;
        let target_ref: WireRef = serde_json::from_value(args["target_ref"].clone())
            .map_err(|_| invalid("bind_ref requires target_ref"))?;
        self.check_dir_cas(
            &parent.container_key().unwrap(),
            args["expected_revision"].as_str(),
        )?;
        let (root, rel, full) = self.dir_parts(&parent)?;
        if std::fs::symlink_metadata(full.join(name)).is_ok() {
            return Err(NfsError::new(
                ErrorCode::NamespaceConflict,
                format!("a native entry named '{}' exists", name),
            ));
        }
        // Anchor the parent dir (lazy anchoring trigger: binding parent).
        let parent_meta = self.dfs_meta(&root, &rel, &full)?;
        let parent_ent =
            self.db
                .ensure_anchor("dir", &root, &rel, parent_meta.id.ino, parent_meta.id.dev, 0, parent_meta.mtime)?;
        let entry_id = match &target_ref {
            WireRef::Object { obj_id, .. } => {
                self.db
                    .binding_create(parent_ent.node_id, name, "object", None, Some(obj_id))?
            }
            live => {
                let target = self.resolve_ref_for(actor, live, Level::Traverse, "read")?;
                let (target_id, _) = self.require_stable_node(&target)?;
                self.db
                    .binding_create(parent_ent.node_id, name, "live", Some(target_id), None)?
            }
        };
        // Re-resolve the parent so the bump sees its anchored identity.
        let parent = self.resolve_native(&root, &rel)?;
        let revision =
            self.bump_dir(&parent, "entries_changed", Some(json!({"added":[name]})));
        Ok(json!({"entry_ref": format!("be_{}", entry_id), "revision": revision}))
    }

    pub fn op_unlink(&self, actor: &Actor, args: &Value) -> NfsResult<Value> {
        let entry_ref = args["entry_ref"]
            .as_str()
            .ok_or_else(|| invalid("unlink requires entry_ref"))?;
        if entry_ref.starts_with("ce_") {
            return Err(invalid("collection entries are unlinked via collection_patch"));
        }
        if entry_ref.starts_with("ne_") {
            return Err(invalid("native entries are destroyed via delete, not unlink"));
        }
        let id: i64 = entry_ref
            .strip_prefix("be_")
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| invalid(format!("'{}' is not a binding entry_ref", entry_ref)))?;
        let b = self
            .db
            .binding_get(id)?
            .ok_or_else(|| stale(format!("entry '{}' no longer exists", entry_ref)))?;
        let parent_anchor = self
            .db
            .anchor_get(b.parent_node_id)?
            .ok_or_else(|| internal("binding parent has no anchor"))?;
        if self.acls.level(actor, &parent_anchor.root_id, &parent_anchor.path) < Level::Write {
            return Err(denied("write", actor));
        }
        let parent_key = ContainerKey::Dir {
            root: parent_anchor.root_id.clone(),
            rel: parent_anchor.path.clone(),
        };
        self.check_dir_cas(&parent_key, args["expected_revision"].as_str())?;
        // Unlink removes only the entry, never the target (NFSP §3.1.1).
        self.db.binding_delete(id)?;
        let revision = self.revisions.bump(&parent_key);
        if parent_anchor.state == "ok" {
            if let Ok(parent) = self
                .resolve_dfs_path(&format!("{}/{}", parent_anchor.root_id, parent_anchor.path))
            {
                self.bus.emit_container_changed(
                    &parent_key,
                    json!(self.node_ref(&parent)),
                    "dir",
                    &revision,
                    "entries_changed",
                    Some(json!({"removed":[b.name]})),
                );
            }
        }
        Ok(json!({ "revision": revision }))
    }

    // ---------- open_write / commit_file ----------

    pub fn op_open_write(&self, actor: &Actor, args: &Value, session: &str) -> NfsResult<Value> {
        let (root, rel, base) = if args.get("ref").map(|v| !v.is_null()).unwrap_or(false) {
            let r: WireRef = serde_json::from_value(args["ref"].clone())
                .map_err(|_| invalid("bad ref"))?;
            match self.resolve_ref_for(actor, &r, Level::Write, "write")? {
                Node::Native { root, rel, meta, .. } if meta.kind == "file" => {
                    (root, rel, Some((meta.size, meta.mtime)))
                }
                _ => return Err(invalid("open_write ref must be a file")),
            }
        } else {
            let parent = self.parent_dir_min(actor, None, args, Level::Traverse)?;
            let name =
                args["name"].as_str().ok_or_else(|| invalid("open_write requires name"))?;
            validate_name(name)?;
            let (root, rel, full) = self.dir_parts(&parent)?;
            let name = &self.upload_name(&root, &full, name)?;
            self.check_no_binding(&parent, name)?;
            let target_rel = rel_join(&rel, name);
            self.require_file_write(actor, &root, &rel, &target_rel, std::fs::symlink_metadata(full.join(name)).is_ok())?;
            let base = match std::fs::symlink_metadata(full.join(name)) {
                Ok(m) if m.is_file() => {
                    let nm = node_meta(&m);
                    Some((nm.size, nm.mtime))
                }
                Ok(_) => {
                    return Err(NfsError::new(
                        ErrorCode::NamespaceConflict,
                        format!("'{}' exists and is not a file", name),
                    ))
                }
                Err(_) => None,
            };
            (root, target_rel, base)
        };
        let expected_len = args["size"].as_u64();
        let fb = self.uploads.create(expected_len)?;
        let lease = match self.leases.acquire(&root, &rel, session, base, fb.clone()) {
            Ok(l) => l,
            Err(e) => {
                self.uploads.abort(&fb);
                return Err(e);
            }
        };
        Ok(json!({
            "fb_handle": fb,
            "upload_url": format!("/nfs/v1/uploads/{}", fb),
            "lease": {
                "lease_id": lease.lease_id,
                "seq": lease.seq,
                "ttl_ms": self.config.lease_ttl_secs * 1000,
            },
            "target": {
                "path": canonical_path(&root, &rel),
                "name": rel.rsplit('/').next().unwrap_or_default(),
                "exists": base.is_some(),
            },
        }))
    }

    pub fn op_abort_write(&self, args: &Value, session: &str) -> NfsResult<Value> {
        let lease_id = args["lease_id"].as_str().ok_or_else(|| invalid("abort_write requires lease_id"))?;
        if let Some(lease) = self.leases.abort(lease_id, session)? {
            self.uploads.abort(&lease.fb_handle);
        }
        Ok(json!({ "aborted": true }))
    }

    pub fn op_commit_file(&self, actor: &Actor, at: Option<&Locator>, args: &Value, session: &str) -> NfsResult<Value> {
        self.commit_file_content(actor, at, args, session, None)
    }

    fn commit_file_content(&self, actor: &Actor, at: Option<&Locator>, args: &Value, session: &str, content: Option<(PathBuf, u64, String)>) -> NfsResult<Value> {
        let parent = self.parent_dir_min(actor, at, args, Level::Traverse)?;
        let asked = args["name"].as_str().ok_or_else(|| invalid("commit_file requires name"))?;
        validate_name(asked)?;
        let (root, rel, full) = self.dir_parts(&parent)?;
        let name = &self.upload_name(&root, &full, asked)?;
        self.check_no_binding(&parent, name)?;
        let target_rel = rel_join(&rel, name);
        self.require_file_write(actor, &root, &rel, &target_rel, std::fs::symlink_metadata(full.join(name)).is_ok())?;
        let target_path = full.join(name);
        let overwrite = args["overwrite"].as_bool().unwrap_or(false);
        self.check_dir_cas(
            &parent.container_key().unwrap(),
            args["expected_revision"].as_str(),
        )?;

        // Lease & bypass-writer checks.
        let lease = self.leases.get(&root, &target_rel);
        let held = match (&lease, args["lease_id"].as_str()) {
            (Some(_), Some(lid)) => Some(self.leases.validate(&root, &target_rel, session, lid)?),
            (Some(l), None) => {
                return Err(NfsError::new(
                    ErrorCode::LeaseConflict,
                    "target has an active write lease; pass lease_id",
                )
                .with("holder_session", json!(l.session.clone())))
            }
            (None, _) => None,
        };
        let current = std::fs::symlink_metadata(&target_path).ok().map(|m| node_meta(&m));
        let identical = match (&content, &current) {
            (Some((_, size, hash)), Some(meta)) if meta.kind == "file" && meta.size == *size => sha256_file(&target_path)? == *hash,
            _ => false,
        };
        if let Some(h) = &held {
            // Re-check against the open_write snapshot (bypass edits conflict loudly).
            match (&h.base, &current) {
                (Some((bs, bm)), Some(cur)) => {
                    if cur.size != *bs || cur.mtime != *bm {
                        if !overwrite {
                            return Err(NfsError::new(
                                ErrorCode::TargetMismatch,
                                "target was modified outside the protocol since open_write",
                            )
                            .with("reason", json!("bypass_modified")));
                        }
                    }
                }
                (None, Some(_)) if !overwrite => {
                    return Err(NfsError::new(
                        ErrorCode::TargetMismatch,
                        "target appeared since open_write",
                    )
                    .with("reason", json!("target_appeared")));
                }
                _ => {}
            }
        } else if current.is_some() && !overwrite && !identical {
            return Err(NfsError::new(
                ErrorCode::TargetMismatch,
                format!("'{}' already exists (open_write it, or pass overwrite:true)", name),
            ));
        }
        if current.as_ref().map(|m| m.kind == "dir").unwrap_or(false) {
            return Err(NfsError::new(
                ErrorCode::NamespaceConflict,
                format!("'{}' is a directory", name),
            ));
        }

        // Obtain content: staged upload, or dedup by hash (秒传).
        let (staged_tmp, size, hash) = if let Some(content) = content {
            content
        } else if let Some(fb) = args["fb_handle"].as_str() {
            if let Some(h) = &held {
                if h.fb_handle != fb {
                    return Err(invalid("fb_handle does not belong to the held lease"));
                }
            }
            let fin = self.uploads.finish(fb)?;
            (fin.path, fin.size, fin.sha256)
        } else if let Some(hash_arg) = args["hash"].as_str() {
            let hex_hash = normalize_hash(hash_arg)?;
            // Dedup only draws from content the actor could read anyway.
            let indexed = self
                .db
                .content_index_get(&hex_hash)?
                .filter(|(r, p, _, _)| self.acls.level(actor, r, p) >= Level::Read);
            let (src_root, src_rel) = match indexed {
                Some((r, p, isize, imtime)) => {
                    match self.verify_content_source(&r, &p, isize, imtime, &hex_hash)? {
                        true => (r, p),
                        false => {
                            self.db.content_index_remove(&hex_hash)?;
                            return Err(NfsError::new(
                                ErrorCode::NeedPull,
                                "content is not available locally; upload it",
                            )
                            .with("obj_id", json!(format!("sha256:{}", hex_hash))));
                        }
                    }
                }
                None => {
                    return Err(NfsError::new(
                        ErrorCode::NeedPull,
                        "content is not available locally; upload it",
                    )
                    .with("obj_id", json!(format!("sha256:{}", hex_hash))))
                }
            };
            let src_cfg = self.config.root(&src_root).ok_or_else(|| stale("root gone"))?;
            let src_path = join_root(&src_cfg.path, &src_rel);
            let tmp = self.config.staging_dir().join(format!("dedup_{}", uuid::Uuid::new_v4().simple()));
            std::fs::copy(&src_path, &tmp)?;
            let size = std::fs::metadata(&tmp)?.len();
            (tmp, size, hex_hash)
        } else {
            return Err(invalid("commit_file requires fb_handle or hash"));
        };

        if current.is_none() {
            self.clear_stale_acls(&root, &target_rel)?;
        }
        // Atomic placement: rename into a temp in the target dir, then rename over.
        if !identical { place_file(&staged_tmp, &target_path)?; }
        let final_meta = lstat(&target_path)?;

        if root == HOST_ROOT {
            host_audit(actor, "write", format_args!("path=/{} size={} overwrite={}", target_rel, size, current.is_some()));
        } else {
            // Refresh anchor if this path is anchored (edit keeps node identity).
            if let Some(a) = self.db.anchor_get_by_path(&root, &target_rel)? {
                self.db.anchor_rebind(
                    a.node_id,
                    final_meta.id.ino,
                    final_meta.id.dev,
                    final_meta.size as i64,
                    final_meta.mtime,
                )?;
                self.db.anchor_set_hash(a.node_id, final_meta.size as i64, final_meta.mtime, &hash)?;
            }
            self.db
                .content_index_put(&hash, &root, &target_rel, size as i64, final_meta.mtime)?;
        }
        if let Some(h) = &held {
            self.leases.release(&root, &target_rel, &h.lease_id);
        }
        let revision =
            self.bump_dir(&parent, "entries_changed", Some(json!({"added":[name]})));
        let node = self.resolve_native(&root, &target_rel)?;
        let mut result = json!({
            "ref": self.node_ref(&node),
            "entry_ref": native_entry_ref(&root, &rel, name, final_meta.id.ino),
            "revision": revision,
            "obj": {"sha256": hash, "size": size},
            "name": name,
        });
        if name != asked {
            result["renamed"] = json!([renamed_entry(asked, name)]);
        }
        Ok(result)
    }

    /// The name an uploaded file or folder gets: `batch_name` in the Zone, the
    /// name as given on the computer.
    fn upload_name(&self, root: &str, dir: &Path, name: &str) -> NfsResult<String> {
        if root == HOST_ROOT {
            return Ok(name.to_string());
        }
        batch_name(dir, name)
    }

    pub async fn op_commit_object(&self, actor: &Actor, at: Option<&Locator>, args: &Value, session: &str, headers: &axum::http::HeaderMap) -> NfsResult<Value> {
        let obj_id = ndn_lib::ObjId::new(args["obj_id"].as_str().ok_or_else(|| invalid("commit_object requires obj_id"))?)
            .map_err(|e| invalid(e.to_string()))?;
        if !obj_id.is_file_object() && !obj_id.is_dir_object() {
            return Err(invalid("commit_object requires a FileObject or DirObject"));
        }
        let principal = crate::ndm::principal(self, headers).await.map_err(|_| denied("read object", actor))?;
        if !crate::ndm::may_read(self, &principal, &obj_id.to_string()).await {
            return Err(denied("read object", actor));
        }
        let asked = args["name"].as_str().ok_or_else(|| invalid("commit_object requires name"))?;
        validate_name(asked)?;
        let parent = self.parent_dir_min(actor, at, args, Level::Traverse)?;
        let (root, rel, full) = self.dir_parts(&parent)?;
        let name = &self.upload_name(&root, &full, asked)?;
        self.check_no_binding(&parent, name)?;
        let target_rel = rel_join(&rel, name);
        normalize_rel(&target_rel)?;
        let target = full.join(name);
        let parent_id = lstat(&full)?.id;
        self.require_file_write(actor, &root, &rel, &target_rel, target.exists())?;
        self.check_dir_cas(&parent.container_key().unwrap(), args["expected_revision"].as_str())?;
        let store = crate::ndm::store(self).await.map_err(|_| internal("named store unavailable"))?;
        let owner = format!("nfs-import:{}", uuid::Uuid::new_v4().simple());
        store.pin(&obj_id, &owner, named_store::PinScope::Recursive, Some(std::time::Duration::from_secs(3600))).await
            .map_err(|e| internal(e.to_string()))?;
        let staged = full.join(format!(".nfs_import_{}", uuid::Uuid::new_v4().simple()));
        let result = async {
            store.extract_object(&obj_id, &staged).await.map_err(|e| NfsError::new(ErrorCode::NeedPull, e.to_string()))?;
            if obj_id.is_file_object() {
                let size = std::fs::metadata(&staged)?.len();
                let hash = sha256_file(&staged)?;
                let mut result = self.commit_file_content(actor, at, args, session, Some((staged.clone(), size, hash)))?;
                result["obj_id"] = json!(obj_id.to_string());
                result["kind"] = json!("file");
                return Ok(result);
            }
            let parent = self.parent_dir(actor, at, args)?;
            if self.dir_parts(&parent)? != (root.clone(), rel.clone(), full.clone()) || lstat(&full)?.id != parent_id {
                return Err(NfsError::new(ErrorCode::NamespaceConflict, "import destination moved during extraction; retry"));
            }
            self.check_dir_cas(&parent.container_key().unwrap(), args["expected_revision"].as_str())?;
            self.check_no_binding(&parent, name)?;
            // Names inside the folder are fixed in staging (rules in fsutil `NameSet`);
            // `renamed` maps each changed one, as paths from the destination folder.
            let mut renamed = Vec::new();
            if name != asked {
                renamed.push(renamed_entry(asked, name));
            }
            let mut pending = vec![(staged.clone(), target_rel.clone(), asked.to_string(), name.to_string())];
            let mut size = 0u64;
            while let Some((path, child_rel, from, to)) = pending.pop() {
                normalize_rel(&child_rel)?;
                if self.acls.level(actor, &root, &child_rel) < Level::Write {
                    return Err(denied("write", actor));
                }
                if self.leases.get(&root, &child_rel).is_some() {
                    return Err(NfsError::new(ErrorCode::LeaseConflict, "import destination has an active write lease"));
                }
                let meta = std::fs::symlink_metadata(&path)?;
                if meta.is_dir() {
                    let mut names = Vec::new();
                    for child in std::fs::read_dir(&path)? {
                        let child_name = child?.file_name().into_string().map_err(|_| invalid("invalid entry name"))?;
                        validate_name(&child_name)?;
                        names.push(child_name);
                    }
                    batch_order(&mut names);
                    let mut assigned = NameSet::new([]);
                    for child_name in names {
                        let fixed = if root == HOST_ROOT { child_name.clone() } else { assigned.assign(&child_name) };
                        if fixed != child_name {
                            std::fs::rename(path.join(&child_name), path.join(&fixed))?;
                            renamed.push(renamed_entry(&rel_join(&from, &child_name), &rel_join(&to, &fixed)));
                        }
                        pending.push((path.join(&fixed), rel_join(&child_rel, &fixed), rel_join(&from, &child_name), rel_join(&to, &fixed)));
                    }
                } else { size = size.saturating_add(meta.len()); }
            }
            let existed = std::fs::symlink_metadata(&target).is_ok();
            if existed {
                if !same_extracted_tree(&staged, &target)? {
                    return Err(NfsError::new(ErrorCode::NamespaceConflict, "directory import requires a new destination name; choose rename or skip"));
                }
            } else {
                self.clear_stale_acls(&root, &target_rel)?;
                std::fs::rename(&staged, &target)?;
            }
            let final_meta = lstat(&target)?;
            let revision = if existed { self.revisions.current(&parent.container_key().unwrap()) }
                else { self.bump_dir(&parent, "entries_changed", Some(json!({"added":[name]}))) };
            if root == HOST_ROOT && !existed {
                host_audit(actor, "write", format_args!("path=/{} dir_object={}", target_rel, obj_id));
            }
            let node = self.resolve_native(&root, &target_rel)?;
            let mut result = json!({"ref":self.node_ref(&node), "entry_ref":native_entry_ref(&root, &rel, name, final_meta.id.ino), "revision":revision, "obj_id":obj_id.to_string(), "kind":"dir", "obj":{"size":size}, "name":name});
            if !renamed.is_empty() {
                result["renamed"] = json!(renamed);
            }
            Ok(result)
        }.await;
        if obj_id.is_dir_object() { let _ = std::fs::remove_dir_all(&staged); }
        else { let _ = std::fs::remove_file(&staged); }
        let _ = store.unpin(&obj_id, &owner).await;
        result
    }

    /// Verifies a content_index hit: sizes must match; a changed mtime triggers
    /// a full hash recompute (the honest slow path — no qcid infra in v1).
    fn verify_content_source(
        &self,
        root: &str,
        rel: &str,
        idx_size: i64,
        idx_mtime: i64,
        expect_hash: &str,
    ) -> NfsResult<bool> {
        let cfg = match self.config.root(root) {
            Some(c) => c,
            None => return Ok(false),
        };
        let path = join_root(&cfg.path, rel);
        let meta = match lstat(&path) {
            Ok(m) if m.kind == "file" => m,
            _ => return Ok(false),
        };
        if meta.size as i64 != idx_size {
            return Ok(false);
        }
        if meta.mtime == idx_mtime {
            return Ok(true);
        }
        let actual = sha256_file(&path)?;
        if actual == expect_hash {
            self.db.content_index_put(expect_hash, root, rel, idx_size, meta.mtime)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    // ---------- probe ----------

    pub fn op_probe(&self, actor: &Actor, args: &Value) -> NfsResult<Value> {
        let digests = args["digests"]
            .as_array()
            .ok_or_else(|| invalid("probe requires digests[]"))?;
        if digests.len() > 4096 {
            return Err(invalid("too many digests (max 4096)"));
        }
        let mut missing = Vec::new();
        for d in digests {
            let hash = d["hash"].as_str().ok_or_else(|| invalid("digest requires hash"))?;
            let size = d["size"].as_i64();
            let hex_hash = normalize_hash(hash)?;
            let indexed = self
                .db
                .content_index_get(&hex_hash)?
                .filter(|(r, p, _, _)| self.acls.level(actor, r, p) >= Level::Read);
            let present = match indexed {
                Some((root, rel, isize, imtime)) => {
                    if size.map(|s| s != isize).unwrap_or(false) {
                        false
                    } else {
                        // Fast path only: (size, mtime) unchanged. A changed
                        // mtime is honestly reported missing; commit-by-hash
                        // still recovers via full re-verification.
                        self.config
                            .root(&root)
                            .and_then(|cfg| lstat(&join_root(&cfg.path, &rel)).ok())
                            .map(|m| m.kind == "file" && m.size as i64 == isize && m.mtime == imtime)
                            .unwrap_or(false)
                    }
                }
                None => false,
            };
            if !present {
                missing.push(d.clone());
            }
        }
        Ok(json!({ "missing": missing }))
    }

    // ---------- meta ----------

    pub fn op_get_meta(&self, actor: &Actor, at: Option<&Locator>, args: &Value) -> NfsResult<Value> {
        let node = self.meta_target(actor, at, args, Level::Read, "read")?;
        let ns: Vec<String> = args["ns"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();
        let anchors = self.meta_anchors(&node)?;
        let records: Vec<Value> = self
            .db
            .meta_get(&anchors, &ns)?
            .into_iter()
            .map(|m| {
                json!({
                    "ns": m.ns, "key": m.key, "value": m.value,
                    "source": m.source, "confidence": m.confidence,
                    "anchor": m.anchor, "visibility": m.visibility,
                })
            })
            .collect();
        Ok(json!({ "records": records }))
    }

    pub fn op_set_meta(&self, actor: &Actor, at: Option<&Locator>, args: &Value) -> NfsResult<Value> {
        let node = self.meta_target(actor, at, args, Level::Write, "write")?;
        if is_host(&node) {
            return Err(host_unsupported("Metadata"));
        }
        let records = args["records"]
            .as_array()
            .ok_or_else(|| invalid("set_meta requires records[]"))?;
        for r in records {
            let ns = r["ns"].as_str().ok_or_else(|| invalid("record requires ns"))?;
            if ns != "user" {
                // ai.* requires a pipeline cap — no cap infrastructure in v1.
                return Err(NfsError::new(
                    ErrorCode::PermissionDenied,
                    format!("only the 'user' ns is writable (got '{}')", ns),
                )
                .with("required_op", json!(format!("meta.write.{}", ns))));
            }
        }
        // Writing meta anchors the node (惰性锚定 trigger).
        let node = match node {
            Node::Native { anchored: None, .. } => {
                let (_, _) = self.require_stable_node(&node)?;
                self.re_resolve(&node)?
            }
            n => n,
        };
        let anchor = self
            .meta_anchors(&node)?
            .into_iter()
            .next()
            .ok_or_else(|| invalid("node cannot carry meta"))?;
        let mut count = 0;
        for r in records {
            let key = r["key"].as_str().ok_or_else(|| invalid("record requires key"))?;
            let visibility = r["visibility"].as_str().unwrap_or("private");
            let source = json!({"kind": "user", "at": unix_now()});
            self.db.meta_set(&anchor, "user", key, &r["value"], &source, visibility)?;
            count += 1;
        }
        self.bus.emit(
            "meta_changed",
            None,
            json!({"anchor": anchor, "ns": ["user"]}),
        );
        Ok(json!({ "updated": count }))
    }

    fn meta_target(&self, actor: &Actor, at: Option<&Locator>, args: &Value, min: Level, op: &str) -> NfsResult<Node> {
        if args.get("ref").map(|v| !v.is_null()).unwrap_or(false) {
            let r: WireRef =
                serde_json::from_value(args["ref"].clone()).map_err(|_| invalid("bad ref"))?;
            self.resolve_ref_for(actor, &r, min, op)
        } else if let Some(at) = at {
            self.resolve_for(actor, at, min, op)
        } else {
            Err(invalid("missing target (at or ref)"))
        }
    }

    fn re_resolve(&self, node: &Node) -> NfsResult<Node> {
        match node {
            Node::Native { root, rel, .. } => self.resolve_native(root, rel),
            n => Ok(n.clone()),
        }
    }

    // ---------- grant / revoke ----------

    pub fn op_grant(&self, actor: &Actor, args: &Value) -> NfsResult<Value> {
        let subtree = if let Some(s) = args.get("subtree").filter(|v| !v.is_null()) {
            let loc: Locator = serde_json::from_value(s.clone())
                .map_err(|_| invalid("bad subtree locator"))?;
            match self.resolve_for(actor, &loc, Level::Manage, "manage")? {
                Node::Native { root, .. } if root == HOST_ROOT => return Err(host_unsupported("A capability")),
                Node::Native { root, rel, .. } => canonical_path(&root, &rel),
                Node::Root => "cyfs:///".to_string(),
                Node::View(v) => format!("view://{}", v.view_id),
                Node::Collection(c) => format!("collection://{}", c.collection_id),
                _ => return Err(invalid("unsupported grant subtree")),
            }
        } else if args.get("ref").map(|v| !v.is_null()).unwrap_or(false) {
            let r: WireRef =
                serde_json::from_value(args["ref"].clone()).map_err(|_| invalid("bad ref"))?;
            match self.resolve_ref_for(actor, &r, Level::Manage, "manage")? {
                Node::Native { root, .. } if root == HOST_ROOT => return Err(host_unsupported("A capability")),
                Node::Native { root, rel, .. } => canonical_path(&root, &rel),
                Node::View(v) => format!("view://{}", v.view_id),
                Node::Collection(c) => format!("collection://{}", c.collection_id),
                _ => return Err(invalid("unsupported grant subtree")),
            }
        } else {
            return Err(invalid("grant requires subtree or ref"));
        };
        let ops: Vec<String> = args["ops"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_else(|| vec!["read".to_string(), "list".to_string()]);
        let expires_at = args["ttl"].as_i64().map(|ttl| unix_now() + ttl);
        let audience = args["audience"].as_str();
        let max_uses = args["max_uses"].as_i64();
        let cap_id = format!("cap_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
        let token_bytes: [u8; 32] = rand::random();
        let token = {
            use base64::Engine;
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(token_bytes)
        };
        let token_hash = hex::encode(Sha256::digest(token.as_bytes()));
        self.db
            .grant_create(&cap_id, &token_hash, &subtree, &ops, audience, expires_at, max_uses)?;
        let mut out = json!({"cap_id": cap_id, "token": token, "subtree": subtree, "ops": ops});
        if let Some(e) = expires_at {
            out["expires_at"] = json!(e);
        }
        Ok(out)
    }

    pub fn op_revoke(&self, actor: &Actor, args: &Value) -> NfsResult<Value> {
        let cap_id =
            args["cap_id"].as_str().ok_or_else(|| invalid("revoke requires cap_id"))?;
        let subtree = self
            .db
            .grant_subtree(cap_id)?
            .ok_or_else(|| not_found(format!("cap '{}' not found", cap_id)))?;
        let managed = match current_zone_cyfs_path(&subtree)? {
            Some(path) => self.path_level(actor, &path)? >= Level::Manage,
            None => self
                .resolve_locator(&Locator { uri: Some(subtree), ..Default::default() })
                .map(|n| self.node_level(actor, &n) >= Level::Manage)
                .unwrap_or(actor.is_admin()),
        };
        if !managed {
            return Err(denied("manage", actor));
        }
        if !self.db.grant_revoke(cap_id)? {
            return Err(not_found(format!("cap '{}' not found", cap_id)));
        }
        Ok(json!({ "revoked": cap_id }))
    }
}

fn normalize_hash(h: &str) -> NfsResult<String> {
    let hex_part = h.strip_prefix("sha256:").unwrap_or(h).to_ascii_lowercase();
    if hex_part.len() != 64 || !hex_part.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid(format!("bad sha256 hash '{}'", h)));
    }
    Ok(hex_part)
}

pub fn sha256_file(path: &Path) -> NfsResult<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Moves `staged` over `target` atomically: rename within the target dir; a
/// cross-device staged file is first copied to a temp sibling of the target.
fn same_extracted_tree(source: &Path, destination: &Path) -> NfsResult<bool> {
    let mut pending = vec![(source.to_path_buf(), destination.to_path_buf())];
    while let Some((source, destination)) = pending.pop() {
        let left = std::fs::symlink_metadata(&source)?;
        let right = match std::fs::symlink_metadata(&destination) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        if right.file_type().is_symlink() || left.is_dir() != right.is_dir() { return Ok(false); }
        if left.is_dir() {
            let children = std::fs::read_dir(&source)?.collect::<Result<Vec<_>, _>>()?;
            if children.len() != std::fs::read_dir(&destination)?.count() { return Ok(false); }
            for child in children { pending.push((child.path(), destination.join(child.file_name()))); }
        } else if left.len() != right.len() || sha256_file(&source)? != sha256_file(&destination)? { return Ok(false); }
    }
    Ok(true)
}

fn place_file(staged: &Path, target: &Path) -> NfsResult<()> {
    match std::fs::rename(staged, target) {
        Ok(()) => Ok(()),
        Err(_) => {
            let dir = target.parent().ok_or_else(|| internal("target has no parent"))?;
            let tmp = dir.join(format!(".nfs_tmp_{}", uuid::Uuid::new_v4().simple()));
            std::fs::copy(staged, &tmp)
                .and_then(|_| std::fs::File::open(&tmp)?.sync_all())
                .map_err(|e| {
                    let _ = std::fs::remove_file(&tmp);
                    NfsError::from(e).ctx("stage copy")
                })?;
            let _ = std::fs::remove_file(staged);
            std::fs::rename(&tmp, target).map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                NfsError::from(e).ctx("final rename")
            })
        }
    }
}

/// Creates one directory of a `mkdir -p` walk. Returns false when a concurrent writer created it first.
fn create_dir_racing(p: &std::path::Path, rel: &str) -> NfsResult<bool> {
    match std::fs::create_dir(p) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => match std::fs::symlink_metadata(p) {
            Ok(m) if m.is_dir() => Ok(false),
            _ => Err(NfsError::new(
                ErrorCode::NamespaceConflict,
                format!("a non-directory exists at '{}'", rel),
            )),
        },
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mkdir_walk_tolerates_a_concurrent_creator() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("a");
        assert!(create_dir_racing(&target, "a").unwrap());
        assert!(!create_dir_racing(&target, "a").unwrap());
        std::fs::write(dir.path().join("f"), b"x").unwrap();
        let err = create_dir_racing(&dir.path().join("f"), "f").unwrap_err();
        assert_eq!(err.code.as_str(), "NAMESPACE_CONFLICT");
    }

    #[test]
    fn hash_normalization() {
        let h = "A".repeat(64);
        assert_eq!(normalize_hash(&h).unwrap(), "a".repeat(64));
        assert_eq!(
            normalize_hash(&format!("sha256:{}", "b".repeat(64))).unwrap(),
            "b".repeat(64)
        );
        assert!(normalize_hash("xyz").is_err());
        assert!(normalize_hash(&"g".repeat(64)).is_err());
    }

    #[test]
    fn sha256_file_streams() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f");
        std::fs::write(&p, b"hello world").unwrap();
        assert_eq!(
            sha256_file(&p).unwrap(),
            hex::encode(Sha256::digest(b"hello world"))
        );
    }

    #[test]
    fn place_file_same_dir() {
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("staged");
        let target = dir.path().join("sub").join("out.txt");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&staged, b"data").unwrap();
        place_file(&staged, &target).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"data");
        assert!(!staged.exists());
    }
}
