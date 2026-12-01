//! Restore acceptance list of nfs-server (notepads/buckyos-app-backup-restore-todo.md §3.11, K3a):
//! share links, Public files and the roots of the two public buckets, read offline from an
//! exported tree. Addresses are built by the same functions the running service uses.

use crate::filedb::FileDb;
use crate::share::db::ListFilter;
use crate::share::{public, ShareMgr};
use anyhow::anyhow;
use buckyos_api::backup_checklist::{
    ChecklistCategory, ChecklistExpect, ChecklistItem, ChecklistSource,
};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn filedb() -> PathBuf {
    Path::new("data").join(".fsdb").join("filedb.sqlite")
}

fn bucket_index(root: &Path) -> anyhow::Result<PathBuf> {
    let paths = buckyos_api::offline_rdb_paths(
        root,
        buckyos_api::NFS_SERVER_SERVICE_NAME,
        None,
        buckyos_api::BUCKET_INDEX_RDB_INSTANCE_ID,
        &buckyos_api::bucket_index_rdb_instance_config(),
    )
    .map_err(|e| anyhow!("bucket-index: {e}"))?;
    let (_, path) = paths
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("bucket-index has no partition"))?;
    Ok(path.strip_prefix(root)?.to_path_buf())
}

/// Main files of the databases `checklist` reads, relative to `root`; a fresh Zone may lack them.
pub fn checklist_databases(root: &Path) -> anyhow::Result<Vec<PathBuf>> {
    Ok(vec![filedb(), bucket_index(root)?])
}

pub fn checklist(src: &ChecklistSource) -> anyhow::Result<Vec<ChecklistItem>> {
    let mut out = shares(src)?;
    out.extend(public_files(src));
    out.extend(ndn_roots(src)?);
    Ok(out)
}

fn item(
    category: ChecklistCategory,
    url: String,
    expect: ChecklistExpect,
    label: String,
) -> ChecklistItem {
    ChecklistItem {
        category,
        url,
        expect,
        label: Some(label),
    }
}

/// `https://share.<zone>/s/<token>/meta` of every link share. A password share answers 401
/// `locked` to a visitor without the cookie; any other live one answers its snapshot.
fn shares(src: &ChecklistSource) -> anyhow::Result<Vec<ChecklistItem>> {
    let path = src.copies.join(filedb());
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let db = FileDb::open(&path)?;
    let mgr = ShareMgr::new(&db)?;
    let base = format!("https://share.{}", src.zone_host);
    let now = src.now as i64;
    let rows = db.share_list(&ListFilter {
        kind: Some("link".into()),
        include_hidden: true,
        limit: i64::MAX,
        ..Default::default()
    })?;
    let mut out = Vec::new();
    for s in rows {
        let Some(cap_id) = s.cap_id.as_deref() else {
            continue;
        };
        let cap = db.share_cap(cap_id)?;
        let policy = db.share_policy(&s.share_id)?;
        let expect = match (&cap, &policy) {
            _ if s.status != "active" => ChecklistExpect::gone(format!("share {}", s.status)),
            (None, _) => ChecklistExpect::gone("no credential"),
            (Some(c), _) if c.revoked => ChecklistExpect::gone("revoked"),
            (Some(c), _) if c.expires_at.is_some_and(|e| e <= now) => {
                ChecklistExpect::gone("expired")
            }
            (Some(c), _) if !c.subtree.starts_with("obj:") => {
                ChecklistExpect::gone("not a snapshot link")
            }
            (_, None) => ChecklistExpect::gone("no link policy"),
            (_, Some(p)) if p.access == "password" => ChecklistExpect {
                status: vec![401],
                json: BTreeMap::from([("/locked".to_string(), json!(true))]),
                note: Some("password protected".into()),
                ..ChecklistExpect::ok()
            },
            _ => {
                let mut expect = ChecklistExpect::ok();
                expect.json.insert("/title".into(), json!(s.title));
                expect
                    .json
                    .insert("/created_at".into(), json!(s.created_at));
                expect
                    .json
                    .insert("/requires_password".into(), json!(false));
                if let Some(v) = db.share_version_get(&s.obj_id)? {
                    let dir = v.obj_type == ndn_lib::OBJ_TYPE_DIR;
                    expect
                        .json
                        .insert("/kind".into(), json!(if dir { "folder" } else { "file" }));
                    expect.json.insert("/name".into(), json!(v.root_name));
                    expect
                        .json
                        .insert("/total_size".into(), json!(v.total_size));
                    expect
                        .json
                        .insert("/item_count".into(), json!(v.item_count));
                    if !dir {
                        expect.json.insert("/file/size".into(), json!(v.total_size));
                    }
                }
                expect
            }
        };
        let url = format!("{}/meta", mgr.link(&base, cap_id));
        out.push(item(
            ChecklistCategory::Share,
            url,
            expect,
            format!("{} ({})", s.title, s.share_id),
        ));
    }
    Ok(out)
}

/// `https://public.<zone>/<path>` of every file under `data/srv/publish` (the gateway serves
/// that folder); a link counts when it stays inside the shareable areas, as `share.public.list` says.
fn public_files(src: &ChecklistSource) -> Vec<ChecklistItem> {
    let srv = src.root.join("data").join("srv");
    if !srv.join("publish").is_dir() {
        return Vec::new();
    }
    let base = format!("https://public.{}", src.zone_host);
    let (seen, _) = public::scan(&srv, src.now as i64, usize::MAX);
    seen.into_iter()
        .filter(|o| o.entry_kind != "dir")
        .map(|o| {
            let expect = match (o.link_ok, o.size) {
                (Some(false), _) => {
                    ChecklistExpect::gone("symlink leads outside srv/publish and srv/library")
                }
                (_, size) => ChecklistExpect {
                    size: size.map(|s| s as u64),
                    ..ChecklistExpect::ok()
                },
            };
            item(
                ChecklistCategory::Public,
                public::url_in(&base, &o.rel_path),
                expect,
                o.rel_path,
            )
        })
        .collect()
}

/// `https://<zone>/ndn/<root>` of every live binding of `public-objects` and `public-cache`
/// (what `/ndn/` admits anonymously); a file root answers its content.
fn ndn_roots(src: &ChecklistSource) -> anyhow::Result<Vec<ChecklistItem>> {
    let path = src.copies.join(bucket_index(src.root)?);
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let store = bucket_store::BucketStore::new(
        bucket_store::IndexDb::open(&path)?,
        named_store::NamedDataMgr::new(),
    );
    let now_ms = src.now as i64 * 1000;
    let mut roots: BTreeMap<String, ChecklistItem> = BTreeMap::new();
    let cache = buckyos_api::nfs_public_cache_bucket();
    for bucket in [buckyos_api::nfs_public_objects_bucket(), cache.clone()] {
        let bindings = match futures::executor::block_on(crate::ndn::public::keys_under(
            &store, &bucket, "",
        )) {
            Ok(b) => b,
            Err(bucket_store::BucketError::BucketNotFound(_)) => continue,
            Err(e) => return Err(e.into()),
        };
        for b in bindings {
            let Some(obj_id) = b.obj_id else { continue };
            let expect = if b.expires_at.is_some_and(|t| t <= now_ms) {
                ChecklistExpect::gone("binding expired")
            } else {
                let file = ndn_lib::ObjId::new(&obj_id).is_ok_and(|id| id.is_file_object());
                // a cache key's content may have been evicted before the export (then 404 already)
                let note = (bucket == cache).then(|| "public cache".to_string());
                ChecklistExpect {
                    size: file.then_some(b.size),
                    note,
                    ..ChecklistExpect::ok()
                }
            };
            let keep = roots
                .get(&obj_id)
                .is_none_or(|known| !known.expect.available && expect.available);
            if keep {
                let url = format!("https://{}/ndn/{obj_id}", src.zone_host);
                roots.insert(
                    obj_id,
                    item(
                        ChecklistCategory::Ndn,
                        url,
                        expect,
                        format!("{bucket}/{}", b.key),
                    ),
                );
            }
        }
    }
    Ok(roots.into_values().collect())
}
