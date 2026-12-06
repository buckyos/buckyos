//! The two ends of an entry definition path (notepads/
//! llm-understand-media-upgrade-todo.md §3.2): `media.result` checks and
//! returns what the kernel reads, `media.refuse` ends a path with the reason
//! the input is not taken.

use super::{function, REFUSE, RESULT, UNSUPPORTED_MEDIA};
use crate::native::{invalid_params, param_str, ExecutionLane, NativeContext, NativeFunction, NativeOutcome};
use async_trait::async_trait;
use buckyos_api::{FunctionObject, ThunkExecutionError};
use serde_json::{json, Map, Value};

/// The result contract: a file the model takes as it is, or a folder.
pub fn result_schema() -> Value {
    json!({
        "type": "object",
        "required": ["kind", "reason"],
        "properties": {
            "kind": {"type": "string", "enum": ["file", "folder"]},
            "obj_id": {"type": "string"},
            "mime": {"type": "string"},
            "name": {"type": "string"},
            "reason": {"type": "string"},
            "transcript": {"type": "boolean"},
            "preprocess": {"type": "object"},
            "manifest_obj_id": {"type": "string"}
        }
    })
}

pub fn result_function_object() -> FunctionObject {
    let mut input = result_schema();
    // A path that went through two judgments (office -> PDF) gives both.
    input["properties"]["reason"] = json!({"type": ["string", "array"]});
    function(
        RESULT,
        true,
        &[],
        json!({
            "type": "object",
            "required": ["output"],
            "additionalProperties": false,
            "properties": {"output": input}
        }),
        "media.understand_result",
        result_schema(),
    )
}

/// The usual extension of a MIME type, for the name a derived file goes by.
pub fn extension_of_mime(mime: &str) -> Option<&'static str> {
    Some(match mime.to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "application/pdf" => "pdf",
        "text/plain" => "txt",
        "text/markdown" => "md",
        "application/json" => "json",
        "audio/mpeg" => "mp3",
        "audio/mp4" => "m4a",
        "audio/wav" => "wav",
        "audio/flac" => "flac",
        "audio/ogg" => "ogg",
        "audio/webm" => "webm",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        _ => return None,
    })
}

/// `name` with the extension `mime` goes by: a fitted PNG of `photo.heic` is
/// `photo.png`, the transcript of `talk.m4a` is `talk.txt`.
pub fn name_for_mime(name: &str, mime: &str) -> String {
    let Some(wanted) = extension_of_mime(mime) else {
        return name.to_string();
    };
    let (stem, current) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.contains(['/', '\\']) => (stem, Some(ext.to_ascii_lowercase())),
        _ => (name, None),
    };
    let same = match current.as_deref() {
        Some(ext) => ext == wanted || (wanted == "jpg" && ext == "jpeg"),
        None => false,
    };
    if same {
        name.to_string()
    } else {
        format!("{}.{wanted}", if stem.is_empty() { "input" } else { stem })
    }
}

/// Checks the contract and fills what a file result leaves out.
pub fn shape_result(output: &Value) -> Result<Value, ThunkExecutionError> {
    let map = output.as_object().ok_or_else(|| invalid_params("`output` must be an object"))?;
    let text = |key: &str| map.get(key).and_then(Value::as_str).filter(|s| !s.is_empty());
    let reason = match map.get("reason") {
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("; "),
        _ => text("reason").unwrap_or("").to_string(),
    };
    if reason.is_empty() {
        return Err(invalid_params("`output.reason` is required"));
    }
    let mut shaped = Map::new();
    match text("kind") {
        Some("file") => {
            let obj_id = text("obj_id").ok_or_else(|| invalid_params("a file result needs `obj_id`"))?;
            let mime = text("mime").ok_or_else(|| invalid_params("a file result needs `mime`"))?;
            let name = name_for_mime(text("name").unwrap_or("input"), mime);
            shaped.insert("kind".into(), json!("file"));
            shaped.insert("obj_id".into(), json!(obj_id));
            shaped.insert("mime".into(), json!(mime));
            shaped.insert("name".into(), json!(name));
            shaped.insert("reason".into(), json!(reason));
            shaped.insert("transcript".into(), json!(map.get("transcript").and_then(Value::as_bool).unwrap_or(false)));
            if let Some(preprocess) = map.get("preprocess").filter(|p| p.is_object()) {
                shaped.insert("preprocess".into(), preprocess.clone());
            }
        }
        Some("folder") => {
            let manifest = text("manifest_obj_id").ok_or_else(|| invalid_params("a folder result needs `manifest_obj_id`"))?;
            shaped.insert("kind".into(), json!("folder"));
            shaped.insert("manifest_obj_id".into(), json!(manifest));
            shaped.insert("reason".into(), json!(reason));
        }
        other => return Err(invalid_params(format!("`output.kind` must be file or folder, not {other:?}"))),
    }
    Ok(Value::Object(shaped))
}

pub struct UnderstandResult;

#[async_trait]
impl NativeFunction for UnderstandResult {
    fn lane(&self) -> ExecutionLane {
        ExecutionLane::Light
    }

    async fn invoke(&self, _ctx: &NativeContext, params: &Value) -> Result<NativeOutcome, ThunkExecutionError> {
        let output = params.get("output").cloned().unwrap_or(Value::Null);
        Ok(NativeOutcome::new(shape_result(&output)?))
    }
}

pub fn refuse_function_object() -> FunctionObject {
    function(
        REFUSE,
        false,
        &[],
        json!({
            "type": "object",
            "required": ["reason"],
            "additionalProperties": false,
            "properties": {"reason": {"type": "string"}}
        }),
        "media.refusal",
        json!({"type": "object"}),
    )
}

/// Always fails with `unsupported_media`: the message is the reason the
/// caller is told, and no model is called.
pub struct Refuse;

#[async_trait]
impl NativeFunction for Refuse {
    fn lane(&self) -> ExecutionLane {
        ExecutionLane::Light
    }

    async fn invoke(&self, _ctx: &NativeContext, params: &Value) -> Result<NativeOutcome, ThunkExecutionError> {
        let reason = param_str(params, "reason")?;
        let reason = if reason.trim().is_empty() { "this input is not taken" } else { reason };
        Err(ThunkExecutionError::new(UNSUPPORTED_MEDIA, reason))
    }
}
