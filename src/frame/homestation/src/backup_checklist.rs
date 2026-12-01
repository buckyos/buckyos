//! Restore acceptance list of HomeStation (notepads/buckyos-app-backup-restore-todo.md §3.11, K3b):
//! every user's public home, feed, entry Heads and objects, as an anonymous visitor reads them,
//! listed offline from the exported database with the service's own visibility rules. The files
//! of public posts are also on `/ndn/` (`sync_public_provision`), so nfs-server's list covers
//! their bytes.

use crate::audience::{allows, Reader, ReaderRelations};
use crate::db::{Conn, Db};
use crate::objects::get_object;
use crate::protocol::{valid_user_segment, EntryRef, HomeRef, ZONE_FEED};
use crate::publish::{get_entry, get_head};
use crate::stream::{display_page, readable_by_grants};
use anyhow::anyhow;
use buckyos_api::backup_checklist::{
    ChecklistCategory, ChecklistExpect, ChecklistItem, ChecklistSource,
};
use rusqlite::params;
use serde_json::json;
use std::path::{Path, PathBuf};

fn database(root: &Path) -> anyhow::Result<PathBuf> {
    let paths = buckyos_api::offline_rdb_paths(
        root,
        buckyos_api::HOMESTATION_SERVICE_NAME,
        None,
        buckyos_api::HOMESTATION_RDB_INSTANCE_ID,
        &buckyos_api::homestation_default_rdb_instance_config(),
    )
    .map_err(|e| anyhow!("homestation database: {e}"))?;
    let (_, path) = paths
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("homestation database has no partition"))?;
    Ok(path.strip_prefix(root)?.to_path_buf())
}

/// Main file of the database `checklist` reads, relative to `root`; a fresh Zone may lack it.
pub fn checklist_databases(root: &Path) -> anyhow::Result<Vec<PathBuf>> {
    Ok(vec![database(root)?])
}

pub fn checklist(src: &ChecklistSource) -> anyhow::Result<Vec<ChecklistItem>> {
    let path = src.copies.join(database(src.root)?);
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let db = Db::open(&path).map_err(|e| anyhow!("{}: {e}", path.display()))?;
    let zone = HomeRef::new(src.zone_host, ZONE_FEED);
    let mut out = vec![item(
        zone.stream(),
        ChecklistExpect::ok(),
        "zone feed".into(),
    )];
    let users = db.with(|c| {
        let mut stmt = c.prepare("SELECT owner FROM published UNION SELECT owner FROM settings")?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    });
    for user in users.map_err(|e| anyhow!("{e}"))? {
        if user.is_empty() || user == ZONE_FEED || !valid_user_segment(&user) {
            continue;
        }
        let home = HomeRef::new(src.zone_host, &user);
        out.extend(
            db.for_owner(&user)
                .with(|c| home_items(c, &home))
                .map_err(|e| anyhow!("home of {user}: {e}"))?,
        );
    }
    Ok(out)
}

fn item(url: String, expect: ChecklistExpect, label: String) -> ChecklistItem {
    ChecklistItem {
        category: ChecklistCategory::Homestation,
        url,
        expect,
        label: Some(label),
    }
}

fn home_items(c: &Conn, home: &HomeRef) -> crate::error::HsResult<Vec<ChecklistItem>> {
    let (anyone, none) = (Reader::Anonymous, ReaderRelations::default());
    let user = &home.user;
    let mut out = Vec::new();

    let posts = display_page(c, &anyone, &none, false, Some("feed"), None, 100, false)?
        .items
        .len();
    let mut profile = ChecklistExpect::ok();
    profile.json.insert("/user".into(), json!(user));
    profile.json.insert("/posts".into(), json!(posts));
    out.push(item(home.base(), profile, user.clone()));

    let feed = display_page(c, &anyone, &none, false, None, None, 20, false)?;
    let mut expect = ChecklistExpect::ok();
    if let (Some(first), Some(last)) = (feed.items.first(), feed.items.last()) {
        expect
            .json
            .insert("/items/0/entry".into(), json!(first.entry));
        expect.json.insert(
            format!("/items/{}/entry", feed.items.len() - 1),
            json!(last.entry),
        );
    }
    out.push(item(home.stream(), expect, format!("{user} feed")));

    let entries = {
        let mut stmt = c.prepare("SELECT entry FROM published WHERE owner=?1 ORDER BY entry")?;
        let rows = stmt
            .query_map(params![c.owner], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    for entry in entries {
        let Some(row) = get_entry(c, &entry)? else {
            continue;
        };
        if !allows(&row.audience, &anyone, &none) {
            continue;
        }
        let Ok(EntryRef::Path {
            home: at,
            namespace,
            key,
        }) = EntryRef::parse(&entry)
        else {
            continue;
        };
        if at.zone != home.zone || &at.user != user {
            continue;
        }
        let Some(head) = get_head(c, &entry)? else {
            continue;
        };
        if get_object(c, &head.head_obj_id)?.is_none() {
            continue;
        }
        out.push(item(
            home.entry(namespace, &key),
            ChecklistExpect::ok(),
            entry,
        ));
    }

    let objects = {
        let mut stmt =
            c.prepare("SELECT DISTINCT obj_id FROM object_grants WHERE owner=?1 ORDER BY obj_id")?;
        let rows = stmt
            .query_map(params![c.owner], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    for obj_id in objects {
        if get_object(c, &obj_id)?.is_none()
            || !readable_by_grants(c, &obj_id, &anyone, &none, false)?
        {
            continue;
        }
        out.push(item(
            format!("{}/objects/{obj_id}", home.base()),
            ChecklistExpect::ok(),
            format!("{user} {obj_id}"),
        ));
    }
    Ok(out)
}
