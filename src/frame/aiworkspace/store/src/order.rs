use super::*;
use aiworkspace_core::access::Access;
use aiworkspace_core::canonical::parse_strict;
use aiworkspace_core::standard::ORDER_SCHEMA;
use aiworkspace_core::value::{reference_entity_id, reference_record_id};
use ndn_lib::OrderObject;

fn invalid() -> WsError {
    WsError::invalid_schema("invalid cyorder or order source projection")
}

fn conflict() -> WsError {
    WsError::invalid_op("order already linked or superseded; reload the current version")
}

fn validate_order(row: &RecordRow) -> WsResult<()> {
    let text = row
        .values
        .get("object")
        .and_then(Value::as_str)
        .filter(|s| s.len() <= 65536)
        .ok_or_else(invalid)?;
    let json = parse_strict(text).map_err(|_| invalid())?;
    if canonical_json(&json)? != text {
        return Err(invalid());
    }
    let (order, id) = OrderObject::from_json_value_checked(json).map_err(|_| invalid())?;
    if row.values.get("object_id") != Some(&json!(id.to_string()))
        || row.values.get("identity") != Some(&json!(order.identity_key()))
        || row.values.get("title") != Some(&json!(order.items[0].name))
    {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn check_orders(candidate: &Overlay<'_>, access: &Access, import: bool) -> WsResult<()> {
    let mut sources = BTreeSet::new();
    for (sid, _) in candidate.records.keys() {
        if !sources.insert(sid) {
            continue;
        }
        let Some(source) = candidate
            .entity(sid)?
            .filter(|e| e.schema_id.as_deref() == Some(ORDER_SCHEMA))
        else {
            continue;
        };
        access.require(candidate, &source.entity_id, Cap::Read)?;
        let mut targets = BTreeMap::new();
        let mut identities = BTreeMap::new();
        let mut chains = BTreeMap::<String, BTreeMap<String, String>>::new();
        let mut versions = BTreeSet::new();
        candidate.scan_records(sid, &mut |r| {
            if !r.alive() {
                return Ok(true);
            }
            let target = r.values.get("target").ok_or_else(invalid)?;
            let table = reference_entity_id(target).ok_or_else(invalid)?;
            let record = reference_record_id(target).ok_or_else(invalid)?;
            if candidate
                .records
                .contains_key(&(r.source_id.clone(), r.record_id.clone()))
            {
                validate_order(r)?;
                if !import {
                    access.require(candidate, table, Cap::Read)?;
                    access.require(candidate, table, Cap::Update)?;
                    if !candidate
                        .record(table, record)?
                        .is_some_and(|row| row.alive())
                    {
                        return Err(invalid());
                    }
                }
            }
            let identity = r
                .values
                .get("identity")
                .and_then(Value::as_str)
                .ok_or_else(invalid)?;
            let version = r
                .values
                .get("object_id")
                .and_then(Value::as_str)
                .ok_or_else(invalid)?;
            let previous = r
                .values
                .get("previous")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !versions.insert(version.to_string())
                || targets
                    .insert(identity.to_string(), record.to_string())
                    .is_some_and(|old| old != record)
                || identities
                    .insert(record.to_string(), identity.to_string())
                    .is_some_and(|old| old != identity)
                || chains
                    .entry(identity.to_string())
                    .or_default()
                    .insert(previous.to_string(), version.to_string())
                    .is_some()
            {
                return Err(conflict());
            }
            Ok(true)
        })?;
        for mut chain in chains.into_values() {
            let mut head = String::new();
            while let Some(next) = chain.remove(&head) {
                head = next;
            }
            if !chain.is_empty() {
                return Err(conflict());
            }
        }
    }
    Ok(())
}

impl Workspace {
    pub(crate) fn strip_private_content(doc: &rusqlite::Connection) -> WsResult<()> {
        doc.execute_batch(
            "CREATE TEMP TABLE protected AS SELECT entity_id FROM entities
               WHERE schema_id='buckyos.order@1' OR (type_id='buckyos.dir' AND json_extract(payload_json,'$.meta.private')=1);
             CREATE TEMP TABLE protected_files AS SELECT dst_object_id FROM refs
               WHERE (src_entity_id IN protected OR src_selector GLOB 'postcard/*') AND kind='asset';
             UPDATE table_records SET meta_json=json_remove(meta_json,'$.stamp')
               WHERE source_id IN (SELECT entity_id FROM entities WHERE schema_id='buckyos.footprint@1')
                 AND json_extract(meta_json,'$.stamp.postcard') IS NOT NULL;
             DELETE FROM refs WHERE src_entity_id IN protected OR src_selector GLOB 'postcard/*';
             DELETE FROM assets WHERE object_id IN protected_files
               AND NOT EXISTS (SELECT 1 FROM refs WHERE dst_object_id=object_id AND kind='asset');
             DELETE FROM table_records WHERE source_id IN protected;
             UPDATE entities SET payload_json='{\"meta\":{\"private\":true}}',key_revs_json='{}'
               WHERE entity_id IN protected AND type_id='buckyos.dir';
             DELETE FROM entity_versions WHERE entity_id IN protected;
             DROP TABLE protected_files;
             DROP TABLE protected;",
        ).map_err(db_err)
    }

    pub(crate) fn staged_by(&self, id: &str) -> WsResult<Option<String>> {
        self.local
            .query_row(
                "SELECT principal FROM staged_assets WHERE object_id=?1 AND expires_at>?2",
                params![id, self.now()],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)
    }

    pub fn private_asset(&self, id: &str) -> WsResult<bool> {
        if self.staged_by(id)?.is_some() {
            return Ok(true);
        }
        self.private_reference(id)
    }

    fn private_reference(&self, id: &str) -> WsResult<bool> {
        self.doc
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM refs JOIN entities ON entity_id=src_entity_id
              WHERE dst_object_id=?1 AND kind='asset' AND (src_selector GLOB 'order/*' OR src_selector GLOB 'postcard/*'
                OR (type_id='buckyos.dir' AND json_extract(payload_json,'$.meta.private')=1)))",
                [id],
                |r| r.get(0),
            )
            .map_err(db_err)
    }

    pub(super) fn protect_private_assets(
        &self,
        caller: &Caller,
        candidate: &Overlay<'_>,
        restoring: bool,
    ) -> WsResult<()> {
        let mut checked = BTreeSet::new();
        for edge in candidate
            .ref_add
            .iter()
            .filter(|e| e.kind == "asset" && e.dst_object_id.starts_with("cyfile:"))
        {
            let id = &edge.dst_object_id;
            let order = edge.src_selector.starts_with("order/");
            if order && self.objects.availability(id) != crate::objects::Availability::Available {
                return Err(WsError::new(
                    Code::DependencyUnavailable,
                    "order file unavailable",
                ));
            }
            if !checked.insert((id, order)) || restoring {
                continue;
            }
            let staged = self.staged_by(id)?;
            if staged.as_deref() == Some(caller.principal.as_str()) {
                continue;
            }
            let retired = self.doc.query_row("SELECT EXISTS(SELECT 1 FROM assets WHERE object_id=?1 AND ended_seq IS NOT NULL)", [id], |r| r.get::<_, bool>(0)).map_err(db_err)?;
            if (order || retired || staged.is_some() || self.private_reference(id)?)
                && !self.can_read_asset(caller, id)?
            {
                return Err(WsError::denied("upload or select a readable file"));
            }
        }
        Ok(())
    }
}
