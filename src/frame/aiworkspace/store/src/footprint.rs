use super::*;
use crate::objects::{sniff_prefix, Availability};
use ndn_lib::FootprintObject;

pub(super) fn bucket_for_asset(id: &str) -> &'static str {
    if id.starts_with("cyfoot:") {
        OBJECTS
    } else {
        ASSETS
    }
}

impl Caller {
    fn authored_footprint(&self, row: &RecordRow) -> bool {
        row.values["attribution"] == "self"
            && row.values["added_by"] == self.principal
            && self.did().is_some_and(|did| row.values["actor"] == did)
            && !self.is_agent()
            && self.acting_for.is_none()
            && self.macro_of.is_none()
    }
}

impl Workspace {
    /// Check both the live table row and its version. An independent grant on
    /// another reference to the same bytes does not authorize this postcard.
    pub fn postcard_access(&self, caller: &Caller, file: &str, scope: &Value) -> WsResult<bool> {
        let missing = || WsError::not_found("postcard not found");
        let source = scope["source_id"].as_str().ok_or_else(missing)?;
        let rid = scope["record_id"].as_str().ok_or_else(missing)?;
        let access = self.require_ws_any(caller)?;
        let now = self.now();
        let ctx = self.ctx(&now);
        let table = ctx
            .entity(source)?
            .filter(|e| {
                e.alive()
                    && e.schema_id.as_deref() == Some(aiworkspace_core::standard::FOOTPRINT_SCHEMA)
            })
            .ok_or_else(missing)?;
        if !access.can_read(&ctx, &table)? {
            return Err(missing());
        }
        let row = ctx
            .record(source, rid)?
            .filter(|r| {
                r.alive()
                    && scope["footprint_id"] == r.values["footprint_id"]
                    && aiworkspace_core::plan_table::postcard(r) == Some(file)
            })
            .ok_or_else(missing)?;
        let held = self.doc.query_row(
            "SELECT EXISTS (SELECT 1 FROM assets WHERE object_id=?1 AND bucket_version IS NOT NULL)",
            [file], |r| r.get::<_,bool>(0)).map_err(db_err)?;
        if !held {
            return Err(missing());
        }
        let export = caller.authored_footprint(&row) || access.can(&ctx, source, Cap::Export)?;
        if scope["export"] == true && !export {
            return Err(WsError::denied(
                "downloading another person's postcard requires export",
            ));
        }
        Ok(export)
    }

    fn may_share_file(
        &self,
        caller: &Caller,
        sid: &str,
        file: &str,
        stamp: bool,
        now: &str,
    ) -> WsResult<bool> {
        if self
            .local
            .query_row(
                "SELECT 1 FROM staged_assets WHERE object_id=?1 AND principal=?2 AND expires_at>?3",
                params![file, caller.principal, now],
                |_| Ok(()),
            )
            .optional()
            .map_err(db_err)?
            .is_some()
        {
            return Ok(true);
        }
        let access = self.access(caller)?;
        let ctx = self.ctx(now);
        let mut st = self.doc.prepare_cached("SELECT src_entity_id,src_selector FROM refs WHERE dst_object_id=?1 AND kind='asset'").map_err(db_err)?;
        for row in st
            .query_map([file], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(db_err)?
        {
            let (id, selector) = row.map_err(db_err)?;
            let Some(e) = ctx.entity(&id)?.filter(|e| e.alive()) else {
                continue;
            };
            if !access.can_read(&ctx, &e)? {
                continue;
            }
            if let Some(rid) = selector.strip_prefix("postcard/") {
                // Repeating an already accepted submission must work after
                // its staged upload has become a normal, retained file.
                if id == sid
                    && ctx
                        .record(&id, rid)?
                        .is_some_and(|r| r.alive() && caller.authored_footprint(&r))
                {
                    return Ok(true);
                }
                continue;
            }
            if id == sid || access.can(&ctx, &id, Cap::Manage)? {
                return Ok(true);
            }
            let approved = stamp
                && e.type_id == TYPE_DIR
                && e.payload
                    .get("meta")
                    .is_some_and(|m| m["footprint_stamps"] == true)
                && access.can(&ctx, &id, Cap::Export)?
                && e.created_by.is_some()
                && e.created_by == self.owner()?;
            if e.type_id == TYPE_DIR
                && e.payload
                    .get("members")
                    .and_then(Value::as_object)
                    .is_some_and(|m| {
                        m.values().any(|v| {
                            v["object_id"] == file
                                && (v["added_by"] == caller.principal
                                    || (approved
                                        && (v.get("added_by").is_none()
                                            || v["added_by"].as_str() == e.created_by.as_deref())))
                        })
                    })
            {
                return Ok(true);
            }
            if stamp
                && e.type_id == TYPE_ASSET
                && e.payload.get("object_id") == Some(&json!(file))
                && e.created_by.as_deref() == Some(&caller.principal)
            {
                return Ok(true);
            }
            if let Some(rid) = selector.strip_prefix("footprint/") {
                if ctx.record(&id, rid)?.is_some_and(|r| {
                    r.alive()
                        && r.values["added_by"] == caller.principal
                        && r.values["attribution"] == "self"
                }) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub(super) fn check_footprints(
        &self,
        caller: &Caller,
        opts: &CommitOpts,
        ops: &[Value],
        now: &str,
    ) -> WsResult<Vec<Value>> {
        let mut ids = vec![];
        for (index, op) in ops.iter().enumerate() {
            let import = match op["op"].as_str() {
                Some("table.put_footprint") => false,
                Some("table.import_footprint") => true,
                _ => continue,
            };
            let (f, id) = FootprintObject::from_json_value_checked(op["object"].clone())
                .map_err(|e| WsError::invalid_schema(e.to_string()))?;
            if !import {
                if caller.is_agent()
                    || caller.acting_for.is_some()
                    || opts.as_principal.is_some()
                    || caller.macro_of.is_some()
                    || caller.did() != Some(f.actor.as_str())
                {
                    return Err(WsError::denied(
                        "a footprint requires confirmation by the account matching actor DID",
                    ));
                }
                if f.tz
                    .as_ref()
                    .is_some_and(|tz| tz.parse::<chrono_tz::Tz>().is_err())
                {
                    return Err(WsError::invalid_schema("unknown footprint time zone"));
                }
            }
            let card = aiworkspace_core::plan_table::postcard_file(op)?;
            for file in f
                .child_objs()
                .into_iter()
                .map(|child| child.to_string())
                .chain(card.map(str::to_owned))
            {
                let stamp = f.stamp.as_ref() == Some(&file);
                // A server-generated inverse restores the previously authorized
                // files, which need no remaining live reference after a correction.
                if !opts.import
                    && opts.undoes.is_none()
                    && !self.may_share_file(
                        caller,
                        op["source_id"].as_str().unwrap_or_default(),
                        &file,
                        stamp,
                        now,
                    )?
                {
                    return Err(WsError::denied(
                        "upload the file or select a file you may share",
                    ));
                }
                if self.objects.availability(&file) != Availability::Available {
                    if opts.import {
                        continue;
                    }
                    return Err(WsError::new(
                        Code::DependencyUnavailable,
                        "missing footprint file",
                    ));
                }
                let head = self.objects.file_head(&file, 512)?;
                let mime = sniff_prefix(&head);
                if card == Some(file.as_str())
                    && (mime != "image/png"
                        || head.get(12..16) != Some(b"IHDR")
                        || head.get(16..20) != Some(&1200u32.to_be_bytes())
                        || head.get(20..24) != Some(&1280u32.to_be_bytes())
                        || self.objects.file_size(&file)?
                            > aiworkspace_core::canonical::MAX_CHUNK_SIZE)
                {
                    return Err(WsError::invalid_schema(
                        "expected a 1200 × 1280 PNG postcard",
                    ));
                }
                if !mime.starts_with("image/")
                    && (stamp || !(mime.starts_with("audio/") || mime.starts_with("video/")))
                {
                    return Err(WsError::invalid_schema("invalid footprint media type"));
                }
            }
            let record_id = f.identity_key();
            ids.push(json!({"op_index":index,"record_id":&record_id["footprint:".len()..],"footprint_id":id}));
        }
        Ok(ids)
    }

    pub(super) fn reconcile_footprints(&self) -> WsResult<()> {
        let mut st = self
            .local
            .prepare("SELECT key, value FROM local_meta WHERE key GLOB 'pending_footprint/*'")
            .map_err(db_err)?;
        let pending = st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(db_err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_err)?;
        for (journal, key) in pending {
            let held=self.doc.query_row("SELECT 1 FROM assets WHERE object_id=?1 AND bucket_version IS NOT NULL AND bucket_key=?2",params![journal.trim_start_matches("pending_footprint/"),key],|_|Ok(())).optional().map_err(db_err)?.is_some();
            if !held && self.own_key(&key) {
                self.objects.unbind(&self.bucket(OBJECTS)?, &key)?;
            }
            self.local
                .execute("DELETE FROM local_meta WHERE key=?1", [journal])
                .map_err(db_err)?;
        }
        Ok(())
    }

    pub(super) fn retain_footprints(&self, tx: &Connection, ops: &[PlannedOp]) -> WsResult<()> {
        for plan in ops {
            if !matches!(
                plan.op["op"].as_str(),
                Some("table.put_footprint" | "table.import_footprint")
            ) {
                continue;
            }
            let body = &plan.op["object"];
            let (id, text) = aiworkspace_core::canonical::named_object("cyfoot", body)?;
            let f = FootprintObject::from_obj_data_checked(
                &ndn_lib::ObjId::new(&id).map_err(|e| WsError::invalid_schema(e.to_string()))?,
                &text,
            )
            .map_err(|e| WsError::invalid_schema(e.to_string()))?;
            let key = format!("{}/footprint/{id}", self.workspace_id);
            let bucket = self.bucket(OBJECTS)?;
            let version = if let Some((_, version)) = self.objects.binding(&bucket, &key)? {
                version
            } else {
                self.local
                    .execute(
                        "INSERT OR REPLACE INTO local_meta(key,value) VALUES (?1,?2)",
                        params![format!("pending_footprint/{id}"), key],
                    )
                    .map_err(db_err)?;
                self.objects.put_footprint(&id, &text)?;
                let mut members = BTreeMap::from([(id.clone(), text.len() as u64)]);
                for child in f.child_objs() {
                    self.objects.add_member(&child.to_string(), &mut members)?;
                }
                self.objects.retain(&bucket, &key, &members)?.1
            };
            tx.execute(
                "UPDATE assets SET bucket_key=?2,bucket_version=?3 WHERE object_id=?1",
                params![id, key, version],
            )
            .map_err(db_err)?;
        }
        Ok(())
    }
}
