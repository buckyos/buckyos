use super::*;
use bucket_store::{Availability, BucketError, BucketResult, Caller};
use buckyos_api::{
    repo_service_packages_bucket, AppId, CONTROL_PANEL_SERVICE_NAME, OBJ_TYPE_APP_DOC, SHELF_META_APP_ID,
    SHELF_META_PIKG_DIGEST, SHELF_META_SHOW_NAME, SHELF_SHARE_DURATIONS,
};
use ndn_lib::{load_named_obj_and_verify, FileObject, ObjId, OBJ_TYPE_FILE};

pub(crate) fn is_shelf(share: &ShareRow) -> bool {
    share.source_path.starts_with("repo:")
}

fn field<'a>(file: &'a FileObject, key: &str) -> NfsResult<&'a str> {
    file.meta
        .get(key)
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| invalid(format!("shelf package has no {key}")))
}

pub(crate) async fn package(state: &SharedState, content_id: &str) -> NfsResult<(FileObject, Value)> {
    let zone = state
        .config
        .share
        .zone_host
        .as_deref()
        .filter(|z| !z.is_empty())
        .ok_or_else(|| invalid("share_host_unavailable: shelf links require a Zone host"))?;
    let id = ObjId::new(content_id).map_err(|_| invalid("invalid content_id"))?;
    if !id.is_file_object() || id.obj_hash.len() != 32 || id.to_string() != content_id {
        return Err(invalid("content_id must identify a shelf file"));
    }
    let store = state.buckets.store(state).await.map_err(super::super::bucket_error)?;
    let object = store.ndm().get_object(&id).await.map_err(|_| not_found("shelf package unavailable"))?;
    let file: FileObject = load_named_obj_and_verify(&id, &object).map_err(|_| invalid("invalid shelf file object"))?;
    let app_id = AppId::parse(field(&file, SHELF_META_APP_ID)?).map_err(invalid)?;
    let version = field(&file, "version")?;
    if file.name != format!("{app_id}.pikg") || version.contains(['/', '\\']) || file.size == 0 {
        return Err(invalid("invalid shelf package name, version or size"));
    }
    let doc = ObjId::new(field(&file, "app_doc_id")?).map_err(|_| invalid("invalid shelf AppDoc id"))?;
    if doc.obj_type != OBJ_TYPE_APP_DOC || doc.obj_hash.len() != 32 {
        return Err(invalid("invalid shelf AppDoc id"));
    }
    let digest = field(&file, SHELF_META_PIKG_DIGEST)?;
    if !digest.strip_prefix("sha256:").is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(invalid("invalid shelf PIKG digest"));
    }
    let key = format!("{}/{version}", file.name);
    let binding = store.head(&repo_service_packages_bucket(), &Caller::system(), &key, None).await;
    if !matches!(binding, Ok((b, Availability::Local)) if b.obj_id.as_deref() == Some(content_id)) {
        return Err(not_found("shelf package unavailable or no longer bound to this version"));
    }
    let install = json!({
        "source_zone": zone,
        "app_id": app_id,
        "version": version,
        "app_doc_object_id": doc,
        "content_id": content_id,
        "size": file.size,
        "pikg_digest": digest,
    });
    Ok((file, install))
}

fn link(state: &SharedState, share: &ShareRow) -> NfsResult<Value> {
    let cap_id = share.cap_id.as_deref().ok_or_else(|| internal("shelf link has no credential"))?;
    let cap = state.db.share_cap(cap_id)?.ok_or_else(|| internal("shelf link credential missing"))?;
    let status = effective_status(share, Some(&cap));
    let mut view = json!({
        "share_id": share.share_id,
        "status": status,
        "created_at": share.created_at,
        "expires_at": cap.expires_at.ok_or_else(|| internal("shelf link must expire"))?,
    });
    if status == "active" && !cap.revoked {
        if let Some(url) = link_url(state, Some(cap_id)) {
            view["url"] = json!(url);
        }
    }
    Ok(view)
}

async fn create(state: &SharedState, owner: &str, content_id: &str, expires_in: i64) -> NfsResult<Value> {
    if !SHELF_SHARE_DURATIONS.contains(&expires_in) {
        return Err(invalid("expires_in must be 1, 7 or 30 days in seconds"));
    }
    if state.config.share.base_url.is_none() {
        return Err(invalid("share_host_unavailable: share links are not configured on this server"));
    }
    let (file, _) = package(state, content_id).await?;
    let source_path = format!("repo:{content_id}");
    let now = unix_now();
    let size = i64::try_from(file.size).map_err(|_| invalid("shelf package too large"))?;
    state.db.share_version_put(&VersionRow {
        obj_id: content_id.into(),
        obj_type: OBJ_TYPE_FILE.into(),
        root_name: file.name.clone(),
        mime: Some(snapshot::base_mime(&file.name)),
        total_size: size,
        item_count: 1,
        source_path: source_path.clone(),
        source_mtime: None,
        source_size: Some(size),
        excluded: json!([]),
        prepared_at: now,
    })?;
    let title = clean_title(file.meta.get(SHELF_META_SHOW_NAME).and_then(Value::as_str), &file.name);
    let ctx = NewCtx {
        owner,
        actor_user: owner,
        actor_app: Some(CONTROL_PANEL_SERVICE_NAME),
        title: &title,
        obj_id: content_id,
        source_path: &source_path,
        source: "system",
    };
    let policy = PolicyInput {
        access: "holder".into(),
        expires_at: Some(now + expires_in),
        allow_download: true,
        password_hash: None,
    };
    let id = create_link_share(state, &ctx, &policy, None, None).await?;
    let share = state.db.share_get(&id)?.ok_or_else(|| internal("shelf link vanished"))?;
    Ok(json!({"share": link(state, &share)?}))
}

async fn revoke(state: &SharedState, actor: &str, share: &ShareRow, reason: &str) -> NfsResult<()> {
    if share.status == "active" {
        let result =
            stop_share(state, share, share.revision, actor, Some(CONTROL_PANEL_SERVICE_NAME), "system", Some(reason))
                .await?;
        if matches!(result, Err(current) if current.status == "active") {
            return Err(NfsError::new(ErrorCode::RevMismatch, "shelf link changed while revoking"));
        }
    }
    Ok(())
}

async fn handle(state: &SharedState, method: &str, args: &Value) -> NfsResult<Value> {
    let owner = str_arg(args, "owner")?;
    let content_id = str_arg(args, "content_id")?;
    let source_path = format!("repo:{content_id}");
    match method {
        "share.shelf.create" => {
            let expires_in = args["expires_in"].as_i64().ok_or_else(|| invalid("expires_in is required"))?;
            create(state, owner, content_id, expires_in).await
        }
        "share.shelf.revoke" => {
            let share = state
                .db
                .share_get(str_arg(args, "share_id")?)?
                .filter(|s| {
                    s.owner_user_id == owner
                        && s.source_path == source_path
                        && s.obj_id == content_id
                        && s.kind == "link"
                })
                .ok_or_else(|| not_found("shelf link not found"))?;
            revoke(state, owner, &share, "revoked").await?;
            Ok(json!({"ok": true}))
        }
        "share.shelf.list" | "share.shelf.revoke_all" => {
            let all = method == "share.shelf.revoke_all";
            let shares = state.db.share_list(&ListFilter {
                owner: (!all).then(|| owner.to_string()),
                kind: Some("link".into()),
                status: all.then(|| "active".into()),
                source_path: Some(source_path),
                obj_id: Some(content_id.into()),
                include_hidden: true,
                limit: -1,
                ..Default::default()
            })?;
            if all {
                for share in shares {
                    revoke(state, owner, &share, "unpublished").await?;
                }
                Ok(json!({"ok": true}))
            } else {
                let items = shares.iter().map(|s| link(state, s)).collect::<NfsResult<Vec<_>>>()?;
                Ok(json!({"items": items}))
            }
        }
        _ => Err(invalid("unknown shelf share method")),
    }
}

pub(crate) async fn dispatch(state: &SharedState, method: &str, args: &Value) -> BucketResult<Value> {
    handle(state, method, args).await.map_err(|e| match e.code {
        ErrorCode::NotFound => BucketError::NoSuchKey(e.message),
        ErrorCode::InvalidArgument => BucketError::InvalidArgument(e.message),
        ErrorCode::RevMismatch => BucketError::Conflict(e.message),
        _ => BucketError::Internal(e.to_string()),
    })
}
