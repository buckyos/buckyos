//! Media by Range (第四期规划 §7.3.2): `asset.stream_url { workspace_id, object_id }` hands out a short-lived address
//! `GET /kapi/aiworkspace/stream/<token>` a `<video>` / `<audio>` element plays from directly (it cannot send a bearer
//! header), with `Range` support so a follower seeks into a long video without fetching all of it.

use crate::{blocking, directory, s, AppState, HTTP_PATH};
use aiworkspace_core::value::format_utc_ms;
use aiworkspace_core::{Code, WsError, WsResult};
use aiworkspace_store::workspace::random_id;
use aiworkspace_store::Caller;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::io::AsyncReadExt;

/// A stream address lives this long; a player asks again when it expired.
const STREAM_TTL_MS: i64 = 6 * 3_600_000;

enum Source {
    Asset { id: String, ws: String, caller: Caller },
    Postcard { id: String, ws: String, caller: Caller, scope: Value },
    Mounted { caller: Caller, params: Value, file: directory::MountedFile },
}

struct Grant {
    source: Source,
    media_type: String,
    size: u64,
    expires_ms: i64,
}

#[derive(Default)]
pub struct Streams {
    map: Mutex<HashMap<String, Arc<Grant>>>,
}

/// `asset.stream_url`: read access to the asset as for `GET …/asset/…`, then a token for its bytes.
pub async fn stream_url(state: &Arc<AppState>, caller: &Caller, p: &Value) -> WsResult<Value> {
    let ws = s(p, "workspace_id")?.to_string();
    if let Some(scope) = p.get("postcard") {
        let id = s(p, "object_id")?.to_string();
        let (st, c, w, o) = (state.clone(), caller.clone(), ws.clone(), id.clone());
        let scope = json!({
            "source_id": s(scope, "source_id")?, "record_id": s(scope, "record_id")?,
            "footprint_id": s(scope, "footprint_id")?, "export": scope["export"] == true,
        });
        let check = scope.clone();
        let (can_export, size) = blocking(move || st.with_ws(&w, |ws| {
            let export = ws.postcard_access(&c, &o, &check)?;
            let asset = ws.asset_info(&o)?.ok_or_else(|| WsError::not_found("postcard unavailable"))?;
            Ok((export, asset.size))
        })).await?;
        let source = Source::Postcard { id, ws, caller: caller.clone(), scope };
        let mut result = issue(state, source, "image/png".into(), size)?;
        result["can_export"] = json!(can_export);
        return Ok(result);
    }
    let directory = p.get("entity_id").map(|_| s(p, "entity_id").map(str::to_owned)).transpose()?;
    if let Some(entity_id) = &directory {
        if p.get("object_id").is_none() {
            let params = json!({ "workspace_id": ws, "entity_id": entity_id, "name": s(p, "name")? });
            let (_, file) = directory::mounted_export(state, caller, &params).await?;
            let size = file.size;
            let source = Source::Mounted { caller: caller.clone(), params, file };
            return issue(state, source, "application/octet-stream".into(), size);
        }
    }
    let object_id = s(p, "object_id")?.to_string();
    let (st, c, o) = (state.clone(), caller.clone(), object_id.clone());
    let workspace = ws.clone();
    let (media_type, size) = blocking(move || {
        st.with_ws(&ws, |w| {
            if let Some(entity_id) = directory {
                let view = w.dir_view(&c, &entity_id)?;
                if !view.can_export || !view.members.values().any(|m| m["object_id"] == o) {
                    return Err(WsError::denied("downloading a directory member requires export"));
                }
            }
            if !w.can_read_asset(&c, &o)? {
                return Err(WsError::not_found("asset not found"));
            }
            let info = w.asset_info(&o)?.ok_or_else(|| WsError::not_found("asset not found"))?;
            Ok((info.media_type, info.size))
        })
    })
    .await?;
    issue(state, Source::Asset { id: object_id, ws: workspace, caller: caller.clone() }, media_type, size)
}

fn issue(state: &AppState, source: Source, media_type: String, size: u64) -> WsResult<Value> {
    let now = (state.svc.clock)();
    let token = random_id("st_");
    let mut map = state.streams.map.lock().unwrap();
    map.retain(|_, g| g.expires_ms > now);
    map.insert(token.clone(), Arc::new(Grant { source, media_type: media_type.clone(), size, expires_ms: now + STREAM_TTL_MS }));
    Ok(json!({ "ok": true, "url": format!("{HTTP_PATH}/stream/{token}"), "media_type": media_type, "size": size, "expires_at": format_utc_ms(now + STREAM_TTL_MS) }))
}

/// At most this many assets in one `asset.grant_preview`.
pub const GRANT_PREVIEW_MAX: usize = 64;

/// `asset.grant_preview { workspace_id, object_ids }` (Preview 用途档 TODO 第二期): the assets among `object_ids` the caller
/// reads (as for `GET …/asset/…`) are handed to the caller's own App session in the content store (nfs-server
/// `bucket.grant_holdings`), so that session may ask nfs-server for their renditions — a still of a picture's size, an
/// inline video (`repr` by `obj_id`) — instead of downloading the original. → `granted` (handed over), `refused` (not
/// readable here); a session that names no App has no content-store session to receive them (`granted: []`,
/// `holder: false`), and the original stands in. As with the print package, what was handed over stays readable to that
/// session by its id.
pub async fn grant_preview(state: &Arc<AppState>, caller: &Caller, p: &Value) -> WsResult<Value> {
    let ws = p.get("workspace_id").and_then(Value::as_str).ok_or_else(|| WsError::invalid_op("workspace_id required"))?.to_string();
    let mut ids: Vec<String> = p
        .get("object_ids")
        .and_then(Value::as_array)
        .ok_or_else(|| WsError::invalid_op("object_ids must be an array of strings"))?
        .iter()
        .map(|v| v.as_str().map(str::to_string).ok_or_else(|| WsError::invalid_op("object_ids must be an array of strings")))
        .collect::<WsResult<_>>()?;
    ids.sort();
    ids.dedup();
    if ids.len() > GRANT_PREVIEW_MAX {
        return Err(WsError::invalid_op(format!("at most {GRANT_PREVIEW_MAX} object_ids at a time")));
    }
    let (st, c) = (state.clone(), caller.clone());
    blocking(move || {
        let (readable, refused): (Vec<String>, Vec<String>) = st.with_ws(&ws, |w| {
            let mut split = (Vec::new(), Vec::new());
            for id in ids {
                if ndn_lib::ObjId::new(&id).is_ok() && w.can_read_asset(&c, &id)? && !w.private_asset(&id)? {
                    split.0.push(id);
                } else {
                    split.1.push(id);
                }
            }
            Ok(split)
        })?;
        let Some(app) = c.app_id.as_deref() else {
            return Ok(json!({ "ok": true, "granted": [], "refused": refused, "holder": false }));
        };
        if !readable.is_empty() {
            st.svc.objects.grant_holdings(&c.principal, app, &readable)?;
        }
        Ok(json!({ "ok": true, "granted": readable, "refused": refused, "holder": true }))
    })
    .await
}

/// At most this many files in one `asset.grant_use`.
pub const GRANT_USE_MAX: usize = 200;

/// The loan's mark at nfs-server.
fn use_tag(ws: &str) -> String {
    format!("aiws/{ws}")
}

/// `asset.grant_use { workspace_id, files: [{ entity_id, object_id }] }` (智能视频剪辑 A2): lends the originals a work is
/// made from to the caller's own App session in the content store, so that its Workflow run may read them. Each file is
/// judged where it is used from: `read` and `export` on the directory (or asset) named, which holds exactly this object
/// now. All or none — one that is refused lends nothing, and is named by its place in the list, without a word about
/// what it is. `asset.release_use { workspace_id, object_ids }` ends the loan; the caller does so as soon as the run is
/// accepted (the run reads through tokens of its own).
pub async fn grant_use(state: &Arc<AppState>, caller: &Caller, p: &Value) -> WsResult<Value> {
    let ws = s(p, "workspace_id")?.to_string();
    let files: Vec<(String, String)> = p
        .get("files")
        .and_then(Value::as_array)
        .filter(|list| !list.is_empty() && list.len() <= GRANT_USE_MAX)
        .ok_or_else(|| WsError::invalid_op(format!("files: 1…{GRANT_USE_MAX} of {{ entity_id, object_id }}")))?
        .iter()
        .map(|f| Ok((s(f, "entity_id")?.to_string(), s(f, "object_id")?.to_string())))
        .collect::<WsResult<_>>()?;
    let (st, c) = (state.clone(), caller.clone());
    blocking(move || {
        let (found, refused) = st.with_ws(&ws, |w| {
            let (mut found, mut refused) = (Vec::new(), Vec::new());
            for (i, (entity, object)) in files.iter().enumerate() {
                match w.usable_file(&c, entity, object)? {
                    Ok(info) => found.push(json!({ "entity_id": entity, "object_id": object, "media_type": info.media_type, "size": info.size })),
                    Err(reason) => refused.push(json!({ "index": i, "entity_id": entity, "reason": reason })),
                }
            }
            Ok((found, refused))
        })?;
        if !refused.is_empty() {
            return Err(WsError::sub(Code::PermissionDenied, "ASSET_NOT_USABLE", format!("{} of {} files may not be used", refused.len(), files.len())).with_data(json!({ "refused": refused })));
        }
        let app = c.app_id.as_deref().ok_or_else(|| WsError::denied("the session names no App to lend to"))?;
        let mut ids: Vec<String> = files.into_iter().map(|(_, object)| object).collect();
        ids.sort();
        ids.dedup();
        st.svc.objects.lend_holdings(&c.principal, app, &ids, &use_tag(&ws), true)?;
        Ok(json!({ "ok": true, "files": found }))
    })
    .await
}

/// `asset.release_use`: see [`grant_use`]. Ends only loans of this Workspace to this session, so it asks for no more
/// than entering — also by somebody whose right to the files is gone.
pub async fn release_use(state: &Arc<AppState>, caller: &Caller, p: &Value) -> WsResult<Value> {
    let ws = s(p, "workspace_id")?.to_string();
    let ids = crate::strings(p, "object_ids")?;
    if ids.len() > GRANT_USE_MAX {
        return Err(WsError::invalid_op(format!("at most {GRANT_USE_MAX} object_ids at a time")));
    }
    let (st, c) = (state.clone(), caller.clone());
    blocking(move || {
        if let (Some(app), false) = (c.app_id.as_deref(), ids.is_empty()) {
            st.svc.objects.lend_holdings(&c.principal, app, &ids, &use_tag(&ws), false)?;
        }
        Ok(json!({ "ok": true }))
    })
    .await
}

/// `bytes=a-b` / `bytes=a-` / `bytes=-n` within `size`.
fn range(headers: &HeaderMap, size: u64) -> Option<Result<(u64, u64), ()>> {
    let v = headers.get(header::RANGE)?.to_str().ok()?;
    let spec = v.strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = spec.split_once('-')?;
    let r = match (a.parse::<u64>().ok(), b.parse::<u64>().ok()) {
        (Some(a), Some(b)) if a <= b => (a, b.min(size.saturating_sub(1))),
        (Some(a), None) => (a, size.saturating_sub(1)),
        (None, Some(n)) if n > 0 => (size.saturating_sub(n), size.saturating_sub(1)),
        _ => return Some(Err(())),
    };
    if size == 0 || r.0 >= size || r.0 > r.1 {
        return Some(Err(()));
    }
    Some(Ok(r))
}

pub async fn serve(State(state): State<Arc<AppState>>, Path(token): Path<String>, headers: HeaderMap) -> Response {
    let grant = {
        let map = state.streams.map.lock().unwrap();
        map.get(&token).filter(|g| g.expires_ms > (state.svc.clock)()).cloned()
    };
    let Some(grant) = grant else { return StatusCode::NOT_FOUND.into_response() };
    let (object_id, private) = match &grant.source {
        Source::Postcard { id, ws, caller, scope } => {
            let (st, c, w, o, check) = (state.clone(), caller.clone(), ws.clone(), id.clone(), scope.clone());
            let access = blocking(move || st.with_ws(&w, |ws| ws.postcard_access(&c, &o, &check))).await;
            match access {
                Err(_) => return StatusCode::NOT_FOUND.into_response(),
                Ok(true) => return ranged(&state, id, "image/png".into(), grant.size, &headers, "private, no-store").await,
                Ok(false) => {
                    // Never hand a reader without export a URL for the full resolution file.
                    let (objects, file) = (state.svc.objects.clone(), id.clone());
                    let preview = blocking(move || {
                        let bytes = objects.file_head(&file, aiworkspace_core::canonical::MAX_CHUNK_SIZE)?;
                        let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                            .map_err(|_| WsError::invalid_schema("invalid postcard"))?;
                        let mut png = Vec::new();
                        image.thumbnail(600, 640).write_with_encoder(image::codecs::png::PngEncoder::new(&mut png))
                            .map_err(|e| WsError::io(e.to_string()))?;
                        Ok(png)
                    }).await;
                    let Ok(bytes) = preview else { return StatusCode::GONE.into_response() };
                    return ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "private, no-store")], bytes).into_response();
                }
            }
        }
        Source::Mounted { caller, params, file } => return directory::download_mounted(&state, caller, params, file, &headers).await,
        Source::Asset { id, ws, caller } => {
            let (st, c, workspace, object) = (state.clone(), caller.clone(), ws.clone(), id.clone());
            let private = blocking(move || st.with_ws(&workspace, |w| {
                if !w.can_read_asset(&c, &object)? {
                    return Err(WsError::not_found("asset not found"));
                }
                w.private_asset(&object)
            })).await;
            let Ok(private) = private else { return StatusCode::NOT_FOUND.into_response() };
            (id, private)
        },
    };
    let media_type = grant.media_type.clone();
    let safe = media_type.starts_with("audio/") || media_type.starts_with("video/");
    let ctype = if safe && !media_type.contains(['+', ';']) { media_type } else { "application/octet-stream".to_string() };
    ranged(&state, object_id, ctype, grant.size, &headers, if private { "private, no-store" } else { "private, max-age=3600" }).await
}

/// A stored file's bytes by `Range`, read forward from the store as they go out (never whole in memory).
pub(crate) async fn ranged(state: &AppState, object_id: &str, ctype: String, size: u64, headers: &HeaderMap, cache: &str) -> Response {
    let (start, end, partial) = match range(headers, size) {
        None => (0, size.saturating_sub(1), false),
        Some(Ok((a, b))) => (a, b, true),
        Some(Err(())) => return (StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, format!("bytes */{size}"))]).into_response(),
    };
    let Ok(id) = ndn_lib::ObjId::new(object_id) else { return StatusCode::NOT_FOUND.into_response() };
    let ndm = state.svc.objects.named_store();
    let reader = match ndm.open_reader(&id, None).await {
        Ok((r, _)) => r,
        Err(e) => {
            log::warn!("stream {object_id}: {e}");
            return StatusCode::GONE.into_response();
        }
    };
    let len = if size == 0 { 0 } else { end - start + 1 };
    let body = futures_util::stream::unfold((reader, start, len), |(mut reader, mut skip, mut left)| async move {
        // the store's reader only reads forward: skip to the start of the range, then hand out the range
        let mut buf = vec![0u8; 64 * 1024];
        while skip > 0 {
            let n = (skip as usize).min(buf.len());
            match reader.read(&mut buf[..n]).await {
                Ok(0) | Err(_) => return None,
                Ok(k) => skip -= k as u64,
            }
        }
        if left == 0 {
            return None;
        }
        let n = (left as usize).min(buf.len());
        match reader.read(&mut buf[..n]).await {
            Ok(0) => None,
            Ok(k) => {
                left -= k as u64;
                buf.truncate(k);
                Some((Ok::<_, std::io::Error>(bytes::Bytes::from(buf)), (reader, 0, left)))
            }
            Err(e) => Some((Err(e), (reader, 0, 0))),
        }
    });
    let mut builder = Response::builder()
        .header(header::CONTENT_TYPE, ctype)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, len.to_string())
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CACHE_CONTROL, cache);
    builder = if partial {
        builder.status(StatusCode::PARTIAL_CONTENT).header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}"))
    } else {
        builder.status(StatusCode::OK)
    };
    builder.body(Body::from_stream(body)).unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}
