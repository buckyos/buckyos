/*
功能：
username + ui_session_id + state_key => ui_state_value (可以读写)
也可以进一步通过json_path来读写ui_state中的部分数据


保存在system_config中
/config/users/$userid/desktop/$ui_session_id/$state_key => $state_value

固定的 $ui_session_id：
- default：账号通用（appearance、client_home）
- phone / pad / pc：按设备类型的桌面配置，$state_key 是 layout、taskbar、appearance

桌面上有哪些项目不在这里：它们是用户 home 下 Desktop 文件夹里的文件（见 desktop_folder.rs，
items.* 动作），各 session 只记录项目的位置。

核心接口
1） uisession的管理，包括创建uisession, 删除uisession, 获取uisession列表，重命名uisession
2）针对state_key的读写操作,通过json_path来支持部分写

客户端使用逻辑（Desktop 的 src/desktop/session/sync.ts）
0）修改先存进 localStorage，再带上读到的 revision 用 if_revision 条件写
1）409 时用返回的最新值和本机修改按部分合并后重写，同一部分两边都改了就交给用户选
2）回到前台、恢复联网和写入失败退避后重新读取

*/

use super::agent_mgr::{AgentKv, ZoneKv};
use super::desktop_folder;
use super::ControlPanelServer;
use buckyos_api::get_buckyos_api_runtime;
use buckyos_kit::KVAction;
use buckyos_http_server::*;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::combinators::BoxBody;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

const MAX_STATE_BYTES: usize = 256 * 1024;
const PARTIAL_WRITE_ATTEMPTS: usize = 4;

enum DesktopError {
    Conflict(Value),
    Refused(String),
    Failed(String),
}

impl From<String> for DesktopError {
    fn from(error: String) -> Self {
        Self::Failed(error)
    }
}

enum StateEdit {
    Replace(Value),
    SetPath(String, Value),
    DeletePath(String),
    Delete,
}

/// Config key prefix for desktop UI sessions.
/// Full path: /config/users/{userid}/desktop/{session_id}/{state_key}
fn desktop_session_prefix(userid: &str) -> String {
    format!("users/{}/desktop", userid)
}

fn desktop_session_key(userid: &str, session_id: &str) -> String {
    format!("users/{}/desktop/{}", userid, session_id)
}

fn desktop_state_key(userid: &str, session_id: &str, state_key: &str) -> String {
    format!("users/{}/desktop/{}/{}", userid, session_id, state_key)
}

/// Session metadata is stored under: users/{userid}/desktop/{session_id}/_meta
fn desktop_session_meta_key(userid: &str, session_id: &str) -> String {
    format!("users/{}/desktop/{}/_meta", userid, session_id)
}

/// Session ids and state keys are single config path segments: `[A-Za-z0-9_-]`, at most 64, and a state key
/// never starts with `_` (that is where `_meta` lives).
fn is_path_segment(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn is_state_key(value: &str) -> bool {
    is_path_segment(value) && !value.starts_with('_')
}

/// Read a value at a json_path from a JSON value.
/// json_path uses dot-separated keys, e.g. "theme.colors.primary"
fn json_path_get(value: &Value, json_path: &str) -> Option<Value> {
    let parts: Vec<&str> = json_path.split('.').filter(|p| !p.is_empty()).collect();
    let mut current = value;
    for part in parts {
        match current {
            Value::Object(map) => {
                current = map.get(part)?;
            }
            Value::Array(arr) => {
                let idx: usize = part.parse().ok()?;
                current = arr.get(idx)?;
            }
            _ => return None,
        }
    }
    Some(current.clone())
}

/// Set a value at a json_path in a JSON value, creating intermediate objects as needed.
/// Returns the modified root value.
fn json_path_set(root: &mut Value, json_path: &str, new_value: Value) -> Result<(), String> {
    let parts: Vec<&str> = json_path.split('.').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        *root = new_value;
        return Ok(());
    }

    let mut current = root;
    for (i, part) in parts.iter().enumerate() {
        let is_last = i == parts.len() - 1;
        if is_last {
            match current {
                Value::Object(map) => {
                    map.insert(part.to_string(), new_value);
                    return Ok(());
                }
                Value::Array(arr) => {
                    let idx: usize = part
                        .parse()
                        .map_err(|_| format!("invalid array index: {}", part))?;
                    if idx < arr.len() {
                        arr[idx] = new_value;
                        return Ok(());
                    } else {
                        return Err(format!("array index out of bounds: {}", idx));
                    }
                }
                _ => return Err(format!("cannot index into non-object/array at '{}'", part)),
            }
        } else {
            // Navigate or create intermediate object
            match current {
                Value::Object(map) => {
                    current = map.entry(part.to_string()).or_insert_with(|| json!({}));
                }
                Value::Array(arr) => {
                    let idx: usize = part
                        .parse()
                        .map_err(|_| format!("invalid array index: {}", part))?;
                    if idx < arr.len() {
                        current = &mut arr[idx];
                    } else {
                        return Err(format!("array index out of bounds: {}", idx));
                    }
                }
                _ => {
                    return Err(format!(
                        "cannot navigate through non-object/array at '{}'",
                        part
                    ))
                }
            }
        }
    }
    Ok(())
}

/// Delete a key at a json_path in a JSON value.
fn json_path_delete(root: &mut Value, json_path: &str) -> Result<Option<Value>, String> {
    let parts: Vec<&str> = json_path.split('.').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return Err("empty json_path for delete".to_string());
    }

    let mut current = root;
    for (i, part) in parts.iter().enumerate() {
        let is_last = i == parts.len() - 1;
        if is_last {
            match current {
                Value::Object(map) => return Ok(map.remove(*part)),
                Value::Array(arr) => {
                    let idx: usize = part
                        .parse()
                        .map_err(|_| format!("invalid array index: {}", part))?;
                    if idx < arr.len() {
                        return Ok(Some(arr.remove(idx)));
                    }
                    return Ok(None);
                }
                _ => return Err(format!("cannot delete from non-object/array at '{}'", part)),
            }
        } else {
            match current {
                Value::Object(map) => {
                    current = map
                        .get_mut(*part)
                        .ok_or_else(|| format!("path not found at '{}'", part))?;
                }
                Value::Array(arr) => {
                    let idx: usize = part
                        .parse()
                        .map_err(|_| format!("invalid array index: {}", part))?;
                    current = arr
                        .get_mut(idx)
                        .ok_or_else(|| format!("array index out of bounds: {}", idx))?;
                }
                _ => {
                    return Err(format!(
                        "cannot navigate through non-object/array at '{}'",
                        part
                    ))
                }
            }
        }
    }
    Ok(None)
}

impl ControlPanelServer {
    /// Handle HTTP requests to /api/desktop
    pub(super) async fn handle_desktop_api(
        &self,
        req: http::Request<BoxBody<Bytes, ServerError>>,
    ) -> ServerResult<http::Response<BoxBody<Bytes, ServerError>>> {
        if req.method() != Method::POST {
            return self.desktop_json_response(
                StatusCode::METHOD_NOT_ALLOWED,
                json!({"ok": false, "error": "Method not allowed, use POST"}),
            );
        }

        // Extract auth token
        let token = Self::extract_http_session_token(&req);
        let principal = match self
            .authenticate_session_token_for_method("desktop.api", token)
            .await
        {
            Ok(Some(p)) => p,
            Ok(None) => {
                return self.desktop_json_response(
                    StatusCode::UNAUTHORIZED,
                    json!({"ok": false, "error": "authentication required"}),
                );
            }
            Err(e) => {
                return self.desktop_json_response(
                    StatusCode::UNAUTHORIZED,
                    json!({"ok": false, "error": format!("{}", e)}),
                );
            }
        };

        // Read body
        let body_bytes = req
            .into_body()
            .collect()
            .await
            .map_err(|e| server_err!(ServerErrorCode::BadRequest, "read body: {:?}", e))?
            .to_bytes();

        let body: Value = serde_json::from_slice(&body_bytes)
            .map_err(|e| server_err!(ServerErrorCode::BadRequest, "invalid JSON body: {}", e))?;

        let action = body.get("action").and_then(|v| v.as_str()).unwrap_or("");
        if let Err(error) = principal.require_agent_permission(&format!("desktop.{action}")) {
            return self.desktop_json_response(
                StatusCode::FORBIDDEN,
                json!({"ok": false, "error": error.to_string()}),
            );
        }

        let userid = &principal.username;

        let session_id = body.get("session_id").and_then(|v| v.as_str());
        let state_key = body.get("state_key").and_then(|v| v.as_str());
        if session_id.is_some_and(|id| !is_path_segment(id))
            || state_key.is_some_and(|key| !is_state_key(key))
        {
            return self.desktop_json_response(
                StatusCode::BAD_REQUEST,
                json!({"ok": false, "error": "session_id and state_key must be [A-Za-z0-9_-]{1,64}; a state_key cannot start with _"}),
            );
        }

        let if_revision = match body.get("if_revision") {
            None | Some(Value::Null) => None,
            Some(value) => match value.as_str().and_then(|text| text.parse::<u64>().ok()) {
                Some(revision) => Some(revision),
                None => {
                    return self.desktop_json_response(
                        StatusCode::BAD_REQUEST,
                        json!({"ok": false, "error": "if_revision must be a decimal string"}),
                    );
                }
            },
        };

        let result: Result<Value, DesktopError> = match action {
            "session.list" => self
                .desktop_session_list(userid)
                .await
                .map_err(DesktopError::Failed),
            "session.create" => {
                let name = body
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("default");
                self.desktop_session_create(userid, name)
                    .await
                    .map_err(DesktopError::Failed)
            }
            "session.delete" => {
                let session_id = body
                    .get("session_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing session_id".to_string())
                    .map_err(|e| server_err!(ServerErrorCode::BadRequest, "{}", e))?;
                match ZoneKv::connect().await {
                    Ok(kv) => delete_session(&kv, userid, session_id)
                        .await
                        .map_err(DesktopError::Failed),
                    Err(error) => Err(DesktopError::Failed(error.to_string())),
                }
            }
            "session.rename" => {
                let session_id = body
                    .get("session_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing session_id".to_string())
                    .map_err(|e| server_err!(ServerErrorCode::BadRequest, "{}", e))?;
                let name = body
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing name".to_string())
                    .map_err(|e| server_err!(ServerErrorCode::BadRequest, "{}", e))?;
                self.desktop_session_rename(userid, session_id, name)
                    .await
                    .map_err(DesktopError::Failed)
            }
            "state.get" => {
                let session_id = body
                    .get("session_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing session_id".to_string())
                    .map_err(|e| server_err!(ServerErrorCode::BadRequest, "{}", e))?;
                let state_key = body
                    .get("state_key")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing state_key".to_string())
                    .map_err(|e| server_err!(ServerErrorCode::BadRequest, "{}", e))?;
                let json_path = body.get("json_path").and_then(|v| v.as_str());
                match ZoneKv::connect().await {
                    Ok(kv) => read_state(&kv, userid, session_id, state_key, json_path)
                        .await
                        .map_err(DesktopError::Failed),
                    Err(error) => Err(DesktopError::Failed(error.to_string())),
                }
            }
            "state.set" => {
                let session_id = body
                    .get("session_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing session_id".to_string())
                    .map_err(|e| server_err!(ServerErrorCode::BadRequest, "{}", e))?;
                let state_key = body
                    .get("state_key")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing state_key".to_string())
                    .map_err(|e| server_err!(ServerErrorCode::BadRequest, "{}", e))?;
                let json_path = body.get("json_path").and_then(|v| v.as_str());
                let value = body
                    .get("value")
                    .cloned()
                    .ok_or_else(|| server_err!(ServerErrorCode::BadRequest, "missing value"))?;
                let edit = match json_path {
                    Some(path) => StateEdit::SetPath(path.to_string(), value),
                    None => StateEdit::Replace(value),
                };
                match ZoneKv::connect().await {
                    Ok(kv) => {
                        write_state(&kv, userid, session_id, state_key, edit, if_revision).await
                    }
                    Err(error) => Err(DesktopError::Failed(error.to_string())),
                }
            }
            "state.delete" => {
                let session_id = body
                    .get("session_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing session_id".to_string())
                    .map_err(|e| server_err!(ServerErrorCode::BadRequest, "{}", e))?;
                let state_key = body
                    .get("state_key")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing state_key".to_string())
                    .map_err(|e| server_err!(ServerErrorCode::BadRequest, "{}", e))?;
                let edit = match body.get("json_path").and_then(|v| v.as_str()) {
                    Some(path) => StateEdit::DeletePath(path.to_string()),
                    None => StateEdit::Delete,
                };
                match ZoneKv::connect().await {
                    Ok(kv) => {
                        write_state(&kv, userid, session_id, state_key, edit, if_revision).await
                    }
                    Err(error) => Err(DesktopError::Failed(error.to_string())),
                }
            }
            "items.list" | "items.write" | "items.delete" => {
                return self.desktop_items_action(userid, action, &body).await;
            }
            _ => {
                return self.desktop_json_response(
                    StatusCode::BAD_REQUEST,
                    json!({"ok": false, "error": format!("unknown action: {}", action)}),
                );
            }
        };

        match result {
            Ok(data) => {
                self.desktop_json_response(StatusCode::OK, json!({"ok": true, "data": data}))
            }
            Err(DesktopError::Conflict(latest)) => self.desktop_json_response(
                StatusCode::CONFLICT,
                json!({"ok": false, "error": "conflict", "data": latest}),
            ),
            Err(DesktopError::Refused(error)) => self.desktop_json_response(
                StatusCode::BAD_REQUEST,
                json!({"ok": false, "error": error}),
            ),
            Err(DesktopError::Failed(error)) => self.desktop_json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({"ok": false, "error": error}),
            ),
        }
    }

    // ── Desktop folder (desktop_folder.rs) ──────────────────────────────

    /// The items of the user's Desktop folder; a refused request answers 400, a failed one 500.
    async fn desktop_items_action(
        &self,
        userid: &str,
        action: &str,
        body: &Value,
    ) -> ServerResult<http::Response<BoxBody<Bytes, ServerError>>> {
        let bad_request = |error: String| {
            self.desktop_json_response(
                StatusCode::BAD_REQUEST,
                json!({"ok": false, "error": error}),
            )
        };
        let Some(dir) = desktop_folder::desktop_dir(userid) else {
            return bad_request("this account has no home folder".to_string());
        };
        let name = body.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let result = match action {
            "items.list" => {
                let seed = match desktop_folder::parse_seed(body.get("seed")) {
                    Ok(seed) => seed,
                    Err(error) => return bad_request(error),
                };
                let exists = desktop_folder::folder_exists(&dir).await;
                if seed.is_none() && !exists {
                    return self.desktop_json_response(
                        StatusCode::OK,
                        json!({"ok": true, "data": {
                            "path": desktop_folder::desktop_dfs_path(userid),
                            "created": false,
                            "missing": true,
                            "items": [],
                        }}),
                    );
                }
                let mut seed = seed.unwrap_or_default();
                if !exists {
                    let declared = self.declared_desktop_shortcuts(&seed).await;
                    seed.extend(declared);
                }
                desktop_folder::list_items(&dir, &seed)
                    .await
                    .map(|(created, items)| {
                        json!({
                            "path": desktop_folder::desktop_dfs_path(userid),
                            "created": created,
                            "items": items,
                        })
                    })
            }
            "items.write" => {
                let Some(text) = body.get("text").and_then(|v| v.as_str()) else {
                    return bad_request("missing text".to_string());
                };
                if !desktop_folder::is_desktop_object_name(name) {
                    return bad_request(format!("not a .lnk or .widget name: {}", name));
                }
                let create = body
                    .get("create")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                match desktop_folder::write_item(&dir, name, text, create).await {
                    Err(error) if error.starts_with("exists:") => return bad_request(error),
                    other => other.map(|()| json!({"name": name})),
                }
            }
            _ => {
                if !desktop_folder::is_desktop_object_name(name) {
                    return bad_request(format!("not a .lnk or .widget name: {}", name));
                }
                desktop_folder::delete_item(&dir, name)
                    .await
                    .map(|()| json!({"name": name}))
            }
        };
        match result {
            Ok(data) => {
                self.desktop_json_response(StatusCode::OK, json!({"ok": true, "data": data}))
            }
            Err(error) => {
                log::error!("desktop: {} for {}: {}", action, userid, error);
                self.desktop_json_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    json!({"ok": false, "error": error}),
                )
            }
        }
    }

    /// Shortcuts `system/install_settings` declares for pre-installed Apps; none when it cannot be read.
    async fn declared_desktop_shortcuts(
        &self,
        seed: &[desktop_folder::DesktopSeedItem],
    ) -> Vec<desktop_folder::DesktopSeedItem> {
        let settings = async {
            let runtime = get_buckyos_api_runtime().map_err(|e| e.to_string())?;
            let client = runtime
                .get_system_config_client()
                .await
                .map_err(|e| e.to_string())?;
            let value = client
                .get(super::pre_install_reconciler::INSTALL_SETTINGS_KEY)
                .await
                .map_err(|e| e.to_string())?;
            serde_json::from_str::<buckyos_api::SystemInstallSettings>(&value.value)
                .map_err(|e| e.to_string())
        }
        .await;
        match settings {
            Ok(settings) => desktop_folder::declared_shortcuts(&settings, seed),
            Err(error) => {
                log::warn!(
                    "desktop: install_settings unavailable for desktop shortcuts: {}",
                    error
                );
                Vec::new()
            }
        }
    }

    // ── Session management ──────────────────────────────────────────────

    /// List all UI sessions for a user.
    async fn desktop_session_list(&self, userid: &str) -> Result<Value, String> {
        let runtime = get_buckyos_api_runtime().map_err(|e| format!("get runtime: {}", e))?;
        let client = runtime
            .get_system_config_client()
            .await
            .map_err(|e| format!("get config client: {}", e))?;

        let prefix = desktop_session_prefix(userid);
        let items = client
            .list(&prefix)
            .await
            .map_err(|e| format!("list sessions: {}", e))?;

        // items are direct children under the prefix — each is a session_id
        let mut sessions: Vec<Value> = Vec::new();
        for item in &items {
            let session_id = item
                .strip_prefix(&format!("{}/", prefix))
                .unwrap_or(item)
                .to_string();
            // Skip sub-keys (those containing '/') — we only want session-level entries
            if session_id.contains('/') || session_id.starts_with('_') {
                continue;
            }

            // Try to load metadata
            let meta_key = desktop_session_meta_key(userid, &session_id);
            let meta = match client.get(&meta_key).await {
                Ok(v) => serde_json::from_str::<Value>(&v.value).unwrap_or(json!({})),
                Err(_) => json!({}),
            };

            sessions.push(json!({
                "session_id": session_id,
                "name": meta.get("name").and_then(|v| v.as_str()).unwrap_or(&session_id),
                "created_at": meta.get("created_at"),
                "updated_at": meta.get("updated_at"),
            }));
        }

        Ok(json!({ "sessions": sessions }))
    }

    /// Create a new UI session.
    async fn desktop_session_create(&self, userid: &str, name: &str) -> Result<Value, String> {
        let runtime = get_buckyos_api_runtime().map_err(|e| format!("get runtime: {}", e))?;
        let client = runtime
            .get_system_config_client()
            .await
            .map_err(|e| format!("get config client: {}", e))?;

        let session_id = Uuid::new_v4().to_string();
        let now = chrono::Utc::now().to_rfc3339();

        let meta = json!({
            "name": name,
            "created_at": now,
            "updated_at": now,
        });

        let meta_key = desktop_session_meta_key(userid, &session_id);
        let serialized =
            serde_json::to_string(&meta).map_err(|e| format!("serialize meta: {}", e))?;
        client
            .set(&meta_key, &serialized)
            .await
            .map_err(|e| format!("save session meta: {}", e))?;

        log::info!(
            "desktop: created session {} for user {}",
            session_id,
            userid
        );

        Ok(json!({
            "session_id": session_id,
            "name": name,
            "created_at": now,
        }))
    }

    /// Rename a UI session.
    async fn desktop_session_rename(
        &self,
        userid: &str,
        session_id: &str,
        new_name: &str,
    ) -> Result<Value, String> {
        let runtime = get_buckyos_api_runtime().map_err(|e| format!("get runtime: {}", e))?;
        let client = runtime
            .get_system_config_client()
            .await
            .map_err(|e| format!("get config client: {}", e))?;

        let meta_key = desktop_session_meta_key(userid, session_id);
        let now = chrono::Utc::now().to_rfc3339();

        // Load existing meta or create new
        let mut meta = match client.get(&meta_key).await {
            Ok(v) => serde_json::from_str::<Value>(&v.value).unwrap_or(json!({})),
            Err(_) => json!({}),
        };

        if let Some(obj) = meta.as_object_mut() {
            obj.insert("name".to_string(), json!(new_name));
            obj.insert("updated_at".to_string(), json!(now));
        }

        let serialized =
            serde_json::to_string(&meta).map_err(|e| format!("serialize meta: {}", e))?;
        client
            .set(&meta_key, &serialized)
            .await
            .map_err(|e| format!("save session meta: {}", e))?;

        Ok(json!({
            "session_id": session_id,
            "name": new_name,
        }))
    }

    // ── Helpers ──────────────────────────────────────────────────────────

    fn desktop_json_response(
        &self,
        status: StatusCode,
        body: Value,
    ) -> ServerResult<http::Response<BoxBody<Bytes, ServerError>>> {
        let json_bytes = serde_json::to_vec(&body).unwrap_or_default();
        http::Response::builder()
            .status(status)
            .header("Content-Type", "application/json")
            .body(Self::boxed_http_body(json_bytes))
            .map_err(|e| server_err!(ServerErrorCode::BadRequest, "build response: {}", e))
    }
}

fn state_record(
    session_id: &str,
    state_key: &str,
    current: Option<&(String, u64)>,
    json_path: Option<&str>,
) -> Value {
    let Some((raw, revision)) = current else {
        return json!({
            "session_id": session_id,
            "state_key": state_key,
            "value": Value::Null,
            "version": Value::Null,
            "revision": "0",
            "exists": false,
        });
    };
    let parsed: Value = serde_json::from_str(raw).unwrap_or(Value::String(raw.clone()));
    let value = match json_path {
        Some(path) => json_path_get(&parsed, path).unwrap_or(Value::Null),
        None => parsed,
    };
    json!({
        "session_id": session_id,
        "state_key": state_key,
        "value": value,
        "version": revision,
        "revision": revision.to_string(),
        "exists": true,
    })
}

async fn read_state(
    kv: &dyn AgentKv,
    userid: &str,
    session_id: &str,
    state_key: &str,
    json_path: Option<&str>,
) -> Result<Value, String> {
    let key = desktop_state_key(userid, session_id, state_key);
    let current = kv
        .get(&key)
        .await
        .map_err(|error| format!("get state: {}", error))?;
    Ok(state_record(
        session_id,
        state_key,
        current.as_ref(),
        json_path,
    ))
}

async fn session_meta_action(kv: &dyn AgentKv, userid: &str, session_id: &str) -> Option<KVAction> {
    let now = chrono::Utc::now().to_rfc3339();
    match kv.get(&desktop_session_meta_key(userid, session_id)).await {
        Ok(Some((raw, _))) => {
            let mut meta = serde_json::from_str::<Value>(&raw).ok()?;
            meta.as_object_mut()?
                .insert("updated_at".to_string(), json!(now));
            Some(KVAction::Update(meta.to_string()))
        }
        Ok(None) => Some(KVAction::Update(
            json!({"name": session_id, "created_at": now, "updated_at": now}).to_string(),
        )),
        Err(_) => None,
    }
}

fn edited_state(
    edit: &StateEdit,
    current: Option<&(String, u64)>,
) -> Result<Option<Value>, DesktopError> {
    let stored = || -> Result<Option<Value>, DesktopError> {
        match current {
            Some((raw, _)) => serde_json::from_str::<Value>(raw).map(Some).map_err(|error| {
                DesktopError::Failed(format!("stored state is not JSON: {}", error))
            }),
            None => Ok(None),
        }
    };
    match edit {
        StateEdit::Replace(value) => Ok(Some(value.clone())),
        StateEdit::Delete => Ok(None),
        StateEdit::SetPath(path, value) => {
            let mut root = stored()?.unwrap_or_else(|| json!({}));
            json_path_set(&mut root, path, value.clone()).map_err(DesktopError::Refused)?;
            Ok(Some(root))
        }
        StateEdit::DeletePath(path) => {
            let mut root = stored()?
                .ok_or_else(|| DesktopError::Refused("state key not found".to_string()))?;
            json_path_delete(&mut root, path).map_err(DesktopError::Refused)?;
            Ok(Some(root))
        }
    }
}

async fn write_state(
    kv: &dyn AgentKv,
    userid: &str,
    session_id: &str,
    state_key: &str,
    edit: StateEdit,
    if_revision: Option<u64>,
) -> Result<Value, DesktopError> {
    let key = desktop_state_key(userid, session_id, state_key);
    let record =
        |current: Option<&(String, u64)>| state_record(session_id, state_key, current, None);
    let reads_first =
        if_revision.is_some() || matches!(edit, StateEdit::SetPath(..) | StateEdit::DeletePath(..));

    for _ in 0..PARTIAL_WRITE_ATTEMPTS {
        let current = if reads_first {
            Some(
                kv.get(&key)
                    .await
                    .map_err(|error| DesktopError::Failed(format!("get state: {}", error)))?,
            )
        } else {
            None
        };
        if let (Some(expected), Some(current)) = (if_revision, current.as_ref()) {
            if current.as_ref().map_or(0, |(_, revision)| *revision) != expected {
                return Err(DesktopError::Conflict(record(current.as_ref())));
            }
        }

        let next = edited_state(&edit, current.as_ref().and_then(|value| value.as_ref()))?;
        let serialized = match &next {
            Some(value) => Some(
                serde_json::to_string(value)
                    .map_err(|error| DesktopError::Failed(format!("serialize state: {}", error)))?,
            ),
            None => None,
        };
        if serialized
            .as_ref()
            .is_some_and(|text| text.len() > MAX_STATE_BYTES)
        {
            return Err(DesktopError::Refused(format!(
                "state value is larger than {} bytes",
                MAX_STATE_BYTES
            )));
        }

        let mut actions = HashMap::new();
        let mut main_key = None;
        match (&serialized, &current) {
            (None, Some(None)) => return Ok(record(None)),
            (None, Some(Some((_, revision)))) => {
                actions.insert(key.clone(), KVAction::Remove);
                main_key = Some((key.clone(), *revision));
            }
            (None, None) => {
                actions.insert(key.clone(), KVAction::Remove);
            }
            (Some(text), Some(Some((_, revision)))) => {
                actions.insert(key.clone(), KVAction::Update(text.clone()));
                main_key = Some((key.clone(), *revision));
            }
            (Some(text), Some(None)) => {
                actions.insert(key.clone(), KVAction::Create(text.clone()));
            }
            (Some(text), None) => {
                actions.insert(key.clone(), KVAction::Update(text.clone()));
            }
        }
        if serialized.is_some() {
            if let Some(meta) = session_meta_action(kv, userid, session_id).await {
                actions.insert(desktop_session_meta_key(userid, session_id), meta);
            }
        }

        let failure = match kv.exec_tx(actions, main_key).await {
            Ok(()) => None,
            Err(error) => Some(error.to_string()),
        };
        let latest = match (kv.get(&key).await, &failure) {
            (Ok(latest), _) => latest,
            (Err(error), None) => {
                return Err(DesktopError::Failed(format!("read back state: {}", error)))
            }
            (Err(_), Some(error)) => {
                return Err(DesktopError::Failed(format!("set state: {}", error)))
            }
        };
        let Some(error) = failure else {
            return Ok(record(latest.as_ref()));
        };
        if latest.as_ref().map(|(raw, _)| raw) == serialized.as_ref() {
            return Ok(record(latest.as_ref()));
        }
        let moved = match current.as_ref() {
            Some(read) => {
                read.as_ref().map(|(_, revision)| *revision)
                    != latest.as_ref().map(|(_, revision)| *revision)
            }
            None => false,
        };
        if !moved {
            return Err(DesktopError::Failed(format!("set state: {}", error)));
        }
        if if_revision.is_some() {
            return Err(DesktopError::Conflict(record(latest.as_ref())));
        }
    }
    Err(DesktopError::Failed(
        "set state: the value kept changing".to_string(),
    ))
}

async fn delete_session(
    kv: &dyn AgentKv,
    userid: &str,
    session_id: &str,
) -> Result<Value, String> {
    let prefix = desktop_session_key(userid, session_id);
    let children = kv
        .list(&prefix)
        .await
        .map_err(|error| format!("list session keys: {}", error))?;
    let actions: HashMap<String, KVAction> = children
        .iter()
        .map(|child| {
            let name = child.rsplit('/').next().unwrap_or(child);
            (format!("{}/{}", prefix, name), KVAction::Remove)
        })
        .collect();
    let deleted = actions.len();
    if deleted > 0 {
        kv.exec_tx(actions, None)
            .await
            .map_err(|error| format!("delete session keys: {}", error))?;
    }
    let left = kv
        .list(&prefix)
        .await
        .map_err(|error| format!("check session keys: {}", error))?;
    if !left.is_empty() {
        return Err(format!(
            "session {} still has {} keys after delete",
            session_id,
            left.len()
        ));
    }
    log::info!(
        "desktop: deleted session {} for user {} ({} keys removed)",
        session_id,
        userid,
        deleted
    );
    Ok(json!({
        "session_id": session_id,
        "deleted_keys": deleted,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use kRPC::RPCErrors;
    use std::sync::Mutex;

    #[derive(Default)]
    struct StateKv {
        data: Mutex<HashMap<String, String>>,
        revisions: Mutex<HashMap<String, u64>>,
        unreadable: Mutex<Option<String>>,
        keeps: Mutex<Option<String>>,
    }

    impl StateKv {
        fn raw(&self, key: &str) -> Option<String> {
            self.data.lock().unwrap().get(key).cloned()
        }

        fn put(&self, key: &str, value: &str) {
            self.data
                .lock()
                .unwrap()
                .insert(key.to_string(), value.to_string());
            *self
                .revisions
                .lock()
                .unwrap()
                .entry(key.to_string())
                .or_insert(0) += 1;
        }
    }

    #[async_trait]
    impl AgentKv for StateKv {
        async fn get(&self, key: &str) -> Result<Option<(String, u64)>, RPCErrors> {
            if self.unreadable.lock().unwrap().as_deref() == Some(key) {
                return Err(RPCErrors::ReasonError("store offline".to_string()));
            }
            let revision = self.revisions.lock().unwrap().get(key).copied().unwrap_or(0);
            Ok(self.raw(key).map(|value| (value, revision)))
        }

        async fn list(&self, key: &str) -> Result<Vec<String>, RPCErrors> {
            let prefix = format!("{key}/");
            let mut children = self
                .data
                .lock()
                .unwrap()
                .keys()
                .filter_map(|item| item.strip_prefix(&prefix))
                .map(|rest| rest.split('/').next().unwrap().to_string())
                .collect::<Vec<_>>();
            children.sort();
            children.dedup();
            Ok(children)
        }

        async fn exec_tx(
            &self,
            actions: HashMap<String, KVAction>,
            main_key: Option<(String, u64)>,
        ) -> Result<(), RPCErrors> {
            let mut data = self.data.lock().unwrap();
            let mut revisions = self.revisions.lock().unwrap();
            if let Some((key, expected)) = main_key {
                if revisions.get(&key).copied().unwrap_or(0) != expected {
                    return Err(RPCErrors::ReasonError("revision mismatch".to_string()));
                }
            }
            for (key, action) in &actions {
                if matches!(action, KVAction::Create(_)) && data.contains_key(key) {
                    return Err(RPCErrors::ReasonError(format!("{key} exists")));
                }
            }
            let keeps = self.keeps.lock().unwrap().clone();
            for (key, action) in actions {
                *revisions.entry(key.clone()).or_insert(0) += 1;
                match action {
                    KVAction::Create(value) | KVAction::Update(value) => {
                        data.insert(key, value);
                    }
                    KVAction::Remove => {
                        if keeps.as_deref() != Some(key.as_str()) {
                            data.remove(&key);
                        }
                    }
                    _ => unreachable!(),
                }
            }
            Ok(())
        }
    }

    async fn set(
        kv: &StateKv,
        session: &str,
        key: &str,
        edit: StateEdit,
        if_revision: Option<u64>,
    ) -> Result<Value, DesktopError> {
        write_state(kv, "alice", session, key, edit, if_revision).await
    }

    fn conflict(result: Result<Value, DesktopError>) -> Value {
        match result {
            Err(DesktopError::Conflict(latest)) => latest,
            Ok(value) => panic!("written: {value}"),
            Err(DesktopError::Refused(error)) | Err(DesktopError::Failed(error)) => {
                panic!("failed: {error}")
            }
        }
    }

    fn failed(result: Result<Value, DesktopError>) -> String {
        match result {
            Err(DesktopError::Failed(error)) => error,
            Ok(value) => panic!("written: {value}"),
            Err(DesktopError::Refused(error)) => panic!("refused: {error}"),
            Err(DesktopError::Conflict(latest)) => panic!("conflict: {latest}"),
        }
    }

    #[tokio::test]
    async fn a_state_is_created_once_and_updated_at_a_known_revision() {
        let kv = StateKv::default();
        let absent = read_state(&kv, "alice", "pad", "layout", None).await.unwrap();
        assert_eq!(absent["exists"], json!(false));
        assert_eq!(absent["revision"], json!("0"));

        let created = set(&kv, "pad", "layout", StateEdit::Replace(json!({"v": 1})), Some(0))
            .await
            .ok()
            .unwrap();
        assert_eq!(created["revision"], json!("1"));
        assert_eq!(created["value"], json!({"v": 1}));
        let meta: Value =
            serde_json::from_str(&kv.raw("users/alice/desktop/pad/_meta").unwrap()).unwrap();
        assert_eq!(meta["name"], json!("pad"));

        let second = conflict(
            set(&kv, "pad", "layout", StateEdit::Replace(json!({"v": 2})), Some(0)).await,
        );
        assert_eq!(second["value"], json!({"v": 1}));
        assert_eq!(second["revision"], json!("1"));

        let updated = set(&kv, "pad", "layout", StateEdit::Replace(json!({"v": 3})), Some(1))
            .await
            .ok()
            .unwrap();
        assert_eq!(updated["revision"], json!("2"));
        let stale = conflict(
            set(&kv, "pad", "layout", StateEdit::Replace(json!({"v": 4})), Some(1)).await,
        );
        assert_eq!(stale["value"], json!({"v": 3}));
        assert_eq!(
            read_state(&kv, "alice", "pad", "layout", None).await.unwrap()["value"],
            json!({"v": 3})
        );
        assert!(kv.raw("users/bob/desktop/pad/layout").is_none());
    }

    #[tokio::test]
    async fn an_unconditional_write_still_replaces_the_value() {
        let kv = StateKv::default();
        set(&kv, "default", "client_home", StateEdit::Replace(json!({"a": 1})), None)
            .await
            .ok()
            .unwrap();
        let written = set(&kv, "default", "client_home", StateEdit::Replace(json!({"a": 2})), None)
            .await
            .ok()
            .unwrap();
        assert_eq!(written["value"], json!({"a": 2}));
        assert_eq!(written["revision"], json!("2"));
        let custom = "3f2b9c1e-7d1a-4c55-9a0e-1b2c3d4e5f60";
        set(&kv, custom, "window_layout", StateEdit::Replace(json!([1])), None)
            .await
            .ok()
            .unwrap();
        assert_eq!(
            read_state(&kv, "alice", custom, "window_layout", None).await.unwrap()["value"],
            json!([1])
        );
    }

    #[tokio::test]
    async fn a_partial_write_keeps_other_fields_and_stops_when_the_value_cannot_be_read() {
        let kv = StateKv::default();
        let key = "users/alice/desktop/default/appearance";
        set(&kv, "default", "appearance", StateEdit::SetPath("theme".into(), json!("dark")), None)
            .await
            .ok()
            .unwrap();
        assert_eq!(kv.raw(key).unwrap(), r#"{"theme":"dark"}"#);

        kv.put(key, r#"{"theme":"dark","accent":null,"wallpaper":{"fit":"fill"}}"#);
        let written = set(
            &kv,
            "default",
            "appearance",
            StateEdit::SetPath("locale".into(), Value::Null),
            None,
        )
        .await
        .ok()
        .unwrap();
        assert_eq!(
            written["value"],
            json!({"theme": "dark", "accent": null, "locale": null, "wallpaper": {"fit": "fill"}})
        );

        *kv.unreadable.lock().unwrap() = Some(key.to_string());
        let before = kv.raw(key);
        failed(
            set(&kv, "default", "appearance", StateEdit::SetPath("theme".into(), json!("light")), None)
                .await,
        );
        assert_eq!(kv.raw(key), before);
        *kv.unreadable.lock().unwrap() = None;

        kv.put(key, "not json");
        failed(
            set(&kv, "default", "appearance", StateEdit::SetPath("theme".into(), json!("light")), None)
                .await,
        );
        assert_eq!(kv.raw(key).unwrap(), "not json");
    }

    #[tokio::test]
    async fn deleting_a_session_removes_its_keys_and_an_old_write_cannot_bring_it_back() {
        let kv = StateKv::default();
        for session in ["default", "pad"] {
            for key in ["layout", "taskbar", "appearance"] {
                set(&kv, session, key, StateEdit::Replace(json!({"of": session})), None)
                    .await
                    .ok()
                    .unwrap();
            }
        }
        let deleted = delete_session(&kv, "alice", "pad").await.unwrap();
        assert_eq!(deleted["deleted_keys"], json!(4));
        assert!(kv.list("users/alice/desktop/pad").await.unwrap().is_empty());
        assert_eq!(kv.list("users/alice/desktop/default").await.unwrap().len(), 4);

        let late = conflict(
            set(&kv, "pad", "layout", StateEdit::Replace(json!({"old": true})), Some(1)).await,
        );
        assert_eq!(late["exists"], json!(false));
        assert!(kv.raw("users/alice/desktop/pad/layout").is_none());
        assert!(kv.raw("users/alice/desktop/pad/_meta").is_none());
    }

    #[tokio::test]
    async fn a_session_delete_that_leaves_keys_behind_is_reported() {
        let kv = StateKv::default();
        set(&kv, "pc", "layout", StateEdit::Replace(json!({})), None)
            .await
            .ok()
            .unwrap();
        *kv.keeps.lock().unwrap() = Some("users/alice/desktop/pc/layout".to_string());
        let error = delete_session(&kv, "alice", "pc").await.unwrap_err();
        assert!(error.contains("still has 1 keys"), "{error}");
    }

    #[tokio::test]
    async fn a_value_over_the_size_limit_is_refused() {
        let kv = StateKv::default();
        let big = json!({"text": "x".repeat(MAX_STATE_BYTES)});
        assert!(matches!(
            set(&kv, "pc", "layout", StateEdit::Replace(big), Some(0)).await,
            Err(DesktopError::Refused(_))
        ));
        assert!(kv.raw("users/alice/desktop/pc/layout").is_none());
    }

    #[test]
    fn session_ids_and_state_keys_are_single_segments() {
        assert!(is_path_segment("default"));
        assert!(is_path_segment("3f2b9c1e-7d1a-4c55-9a0e-1b2c3d4e5f60"));
        assert!(is_state_key("appearance"));
        assert!(is_state_key("window_layout"));
        assert!(!is_path_segment(""));
        assert!(!is_path_segment("a/b"));
        assert!(!is_path_segment(".."));
        assert!(!is_path_segment(&"a".repeat(65)));
        assert!(!is_state_key("_meta"));
    }

    #[test]
    fn json_path_set_merges_one_field() {
        let mut root = json!({"theme": "light", "wallpaper": {"fit": "fill"}});
        json_path_set(&mut root, "wallpaper.fit", json!("tile")).unwrap();
        json_path_set(&mut root, "locale", json!("zh-CN")).unwrap();
        assert_eq!(
            root,
            json!({"theme": "light", "locale": "zh-CN", "wallpaper": {"fit": "tile"}})
        );
    }
}
