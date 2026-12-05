//! OpenAI family: Videos. A video is an AICC task: `POST /videos` (and
//! `/videos/edits`, `/videos/extensions`) start one and answer with a
//! `video` object whose `id` is the AICC task id; `GET /videos/{id}` reads
//! the caller's own task and `GET /videos/{id}/content` streams the result.
//! AICC tracks the Provider job itself, so a client polls AICC, never the
//! Provider.

use buckyos_api::{
    AiMethodStatus, AiUsage, AiccError, GeneratedVideo, KeyframePosition, ResourceRef,
    VideoCondition, VideoEditRequest, VideoExtendRequest, VideoGenerateRequest, VideoOutputSpec,
    VideoSize,
};
use http::StatusCode;
use serde_json::{json, Map, Value};

use super::form::RequestBody;
use super::openai::{
    check_keys, decode_model, get, opt_str, parse_data_url, req_str, rule, ParamKind, ParamRule,
};
use super::openai_media::{check_body, inline, no_file, opt_integer};
use super::{
    aicc_error, normalized, rpc_error, stream_output, Call, ProtocolBackend, ReplyBody,
    RequestFacts, ServerError, ServerReply, VideoTask, VideoTaskState, INVALID_REQUEST_ERROR,
};

use ParamKind::{DefaultOnly, Mapped};

const MODEL_DOC: &str = "`exact_model`：只接受精确模型名，其它值 404";
const EDIT_MODEL_DOC: &str =
    "AICC 扩展：`exact_model`。`video` 是上传的文件时必填；是 `{\"id\"}` 时默认用那个视频的模型";
const VIDEO_DOC: &str =
    "`video`：上传的视频（内联资源），或 `{\"id\": \"<视频 id>\"}`：调用方自己已完成的视频";

/// `POST /videos` (openai-python `video_create_params.py`, 2026-11), JSON or
/// `multipart/form-data`.
pub(crate) const VIDEOS_PARAMS: &[ParamRule] = &[
    rule("model", Mapped, MODEL_DOC, ""),
    rule("prompt", Mapped, "`prompt`", ""),
    rule("seconds", Mapped, "`output.duration_seconds`：正整数秒（如 `\"8\"`）", ""),
    rule("size", Mapped, "`output.size`：`WxH`；模型给不出时用它最近的尺寸，不拒绝", ""),
    rule("input_reference", Mapped, "第一帧：`keyframe`（`position: start`）。上传的图片，或 `{\"image_url\": \"data:…\" | \"https://…\"}`；`file_id` 拒绝", ""),
];

/// `POST /videos/edits`.
pub(crate) const VIDEOS_EDITS_PARAMS: &[ParamRule] = &[
    rule("model", Mapped, EDIT_MODEL_DOC, ""),
    rule("prompt", Mapped, "`prompt`", ""),
    rule("video", Mapped, VIDEO_DOC, ""),
];

/// `POST /videos/extensions`.
pub(crate) const VIDEOS_EXTENSIONS_PARAMS: &[ParamRule] = &[
    rule("model", Mapped, EDIT_MODEL_DOC, ""),
    rule("prompt", Mapped, "`prompt`", ""),
    rule("seconds", Mapped, "`duration_seconds`：延长的正整数秒", ""),
    rule("video", Mapped, VIDEO_DOC, ""),
];

/// `GET /videos/{video_id}/content` query.
pub(crate) const VIDEO_CONTENT_PARAMS: &[ParamRule] = &[rule(
    "variant",
    DefaultOnly,
    "`video`：AICC 只保存视频本身",
    "AICC keeps the video only; only `video` is accepted",
)];

/// `seconds`: a positive whole number, as a string or a number.
fn decode_seconds(map: &Map<String, Value>) -> Result<Option<f64>, ServerError> {
    let Some(seconds) = opt_integer(map, "seconds")? else {
        return Ok(None);
    };
    if seconds <= 0 {
        return Err(ServerError::invalid_value(
            "seconds",
            "must be a positive whole number.",
        ));
    }
    Ok(Some(seconds as f64))
}

fn decode_size(map: &Map<String, Value>) -> Result<Option<VideoSize>, ServerError> {
    let Some(size) = opt_str(map, "size", "")? else {
        return Ok(None);
    };
    let parsed = size
        .split_once('x')
        .and_then(|(width, height)| Some((width.parse::<u32>().ok()?, height.parse::<u32>().ok()?)))
        .filter(|(width, height)| *width > 0 && *height > 0);
    let (width, height) = parsed.ok_or_else(|| {
        ServerError::invalid_value("size", "must be `WIDTHxHEIGHT`, for example `1280x720`.")
    })?;
    Ok(Some(VideoSize::exact(width, height)))
}

fn decode_input_reference(body: &RequestBody) -> Result<Option<ResourceRef>, ServerError> {
    let files = body.files("input_reference");
    if let Some(value) = get(&body.fields, "input_reference") {
        if !files.is_empty() {
            return Err(ServerError::invalid_value(
                "input_reference",
                "give a file or an object, not both.",
            ));
        }
        let map = value
            .as_object()
            .ok_or_else(|| ServerError::invalid_type("input_reference", "a file or an object"))?;
        check_keys(map, &["image_url", "file_id"], "input_reference")?;
        if get(map, "file_id").is_some() {
            return Err(ServerError::unsupported_parameter(
                "input_reference.file_id",
                "AICC has no file store; upload the image or send it as `image_url`",
            ));
        }
        let url = req_str(map, "image_url", "input_reference")?;
        if let Some((mime, data)) = parse_data_url(url, "input_reference.image_url")? {
            return Ok(Some(ResourceRef::base64(mime, data)));
        }
        if url.starts_with("https://") || url.starts_with("http://") {
            return Ok(Some(ResourceRef::url(url.to_string(), None)));
        }
        return Err(ServerError::invalid_value(
            "input_reference.image_url",
            "must be a data URL or an http(s) URL.",
        ));
    }
    match files.as_slice() {
        [] => Ok(None),
        [file] => {
            let resource = inline(file, "image/png");
            if !matches!(&resource, ResourceRef::Base64 { mime, .. } if mime.starts_with("image/"))
            {
                return Err(ServerError::invalid_value(
                    "input_reference",
                    "must be an image.",
                ));
            }
            Ok(Some(resource))
        }
        _ => Err(ServerError::invalid_value(
            "input_reference",
            "only one image is accepted.",
        )),
    }
}

/// The source video of an edit or extension, and the model it defaults to.
async fn decode_source<H: ProtocolBackend + ?Sized>(
    handler: &H,
    body: &RequestBody,
    call: &Call<'_>,
) -> Result<(ResourceRef, Option<String>), ServerError> {
    let files = body.files("video");
    if let Some(value) = get(&body.fields, "video") {
        if !files.is_empty() {
            return Err(ServerError::invalid_value(
                "video",
                "give a file or an object, not both.",
            ));
        }
        let map = value
            .as_object()
            .ok_or_else(|| ServerError::invalid_type("video", "a file or an object"))?;
        check_keys(map, &["id"], "video")?;
        let id = req_str(map, "id", "video")?;
        let task = video_task(handler, id, call).await?;
        if task.state != VideoTaskState::Completed {
            return Err(not_ready(id, task.state).with_param("video.id"));
        }
        let video = task.videos.first().ok_or_else(|| {
            ServerError::bad_gateway("invalid_response", "AICC recorded no video for this task.")
        })?;
        return Ok((video.resource.clone(), Some(task.model)));
    }
    match files.as_slice() {
        [] => Err(ServerError::missing_parameter("video")),
        [file] => Ok((inline(file, "video/mp4"), None)),
        _ => Err(ServerError::invalid_value(
            "video",
            "only one video is accepted.",
        )),
    }
}

/// `model` of an edit or extension: given, or the source video's.
fn edit_model(
    map: &Map<String, Value>,
    source_model: Option<String>,
) -> Result<String, ServerError> {
    if get(map, "model").is_some() {
        return decode_model(map);
    }
    source_model.ok_or_else(|| ServerError::missing_parameter("model"))
}

pub(crate) async fn create<H: ProtocolBackend + ?Sized>(
    handler: &H,
    call: Call<'_>,
) -> Result<ServerReply, ServerError> {
    let body = call.read_body(true, true)?;
    check_body(&body, VIDEOS_PARAMS)?;
    for name in ["model", "prompt", "seconds", "size"] {
        no_file(&body, name)?;
    }
    let map = &body.fields;
    let model = decode_model(map)?;
    let prompt = req_str(map, "prompt", "")?.to_string();
    let seconds = decode_seconds(map)?;
    let size = decode_size(map)?;
    let mut request = VideoGenerateRequest::new(model.clone(), Some(prompt.clone()));
    if let Some(resource) = decode_input_reference(&body)? {
        request.conditions.push(VideoCondition::Keyframe {
            id: "input_reference".to_string(),
            resource,
            position: KeyframePosition::Start,
        });
    }
    if seconds.is_some() || size.is_some() {
        request.output = Some(VideoOutputSpec {
            duration_seconds: seconds,
            size,
            ..VideoOutputSpec::default()
        });
    }
    request.idempotency_key = call.idempotency_key.clone();
    let facts = RequestFacts {
        model: Some(&model),
        input_param: Some("prompt"),
    };
    let request = normalized(request, VideoGenerateRequest::from_json, facts, call.now_ms)?;
    let response = handler
        .handle_video_generate(request, call.ctx.clone())
        .await
        .map_err(|error| rpc_error(&error, facts, call.now_ms))?;
    started(
        &model,
        Some(&prompt),
        Requested { seconds, size },
        (
            response.status,
            response.error,
            response.task_id,
            response.videos,
            response.usage,
        ),
        facts,
        call.now_ms,
    )
}

pub(crate) async fn edit<H: ProtocolBackend + ?Sized>(
    handler: &H,
    call: Call<'_>,
) -> Result<ServerReply, ServerError> {
    let body = call.read_body(true, true)?;
    check_body(&body, VIDEOS_EDITS_PARAMS)?;
    for name in ["model", "prompt"] {
        no_file(&body, name)?;
    }
    let map = &body.fields;
    let prompt = req_str(map, "prompt", "")?.to_string();
    let (video, source_model) = decode_source(handler, &body, &call).await?;
    let model = edit_model(map, source_model)?;
    let mut request = VideoEditRequest::new(model.clone(), video, prompt.clone());
    request.idempotency_key = call.idempotency_key.clone();
    let facts = RequestFacts {
        model: Some(&model),
        input_param: Some("video"),
    };
    let request = normalized(request, VideoEditRequest::from_json, facts, call.now_ms)?;
    let response = handler
        .handle_video_edit(request, call.ctx.clone())
        .await
        .map_err(|error| rpc_error(&error, facts, call.now_ms))?;
    started(
        &model,
        Some(&prompt),
        Requested::default(),
        (
            response.status,
            response.error,
            response.task_id,
            response.videos,
            response.usage,
        ),
        facts,
        call.now_ms,
    )
}

pub(crate) async fn extend<H: ProtocolBackend + ?Sized>(
    handler: &H,
    call: Call<'_>,
) -> Result<ServerReply, ServerError> {
    let body = call.read_body(true, true)?;
    check_body(&body, VIDEOS_EXTENSIONS_PARAMS)?;
    for name in ["model", "prompt", "seconds"] {
        no_file(&body, name)?;
    }
    let map = &body.fields;
    let prompt = req_str(map, "prompt", "")?.to_string();
    let seconds = decode_seconds(map)?;
    let (video, source_model) = decode_source(handler, &body, &call).await?;
    let model = edit_model(map, source_model)?;
    let mut request = VideoExtendRequest::new(model.clone(), video, prompt.clone());
    request.duration_seconds = seconds;
    request.idempotency_key = call.idempotency_key.clone();
    let facts = RequestFacts {
        model: Some(&model),
        input_param: Some("video"),
    };
    let request = normalized(request, VideoExtendRequest::from_json, facts, call.now_ms)?;
    let response = handler
        .handle_video_extend(request, call.ctx.clone())
        .await
        .map_err(|error| rpc_error(&error, facts, call.now_ms))?;
    started(
        &model,
        Some(&prompt),
        Requested {
            seconds,
            size: None,
        },
        (
            response.status,
            response.error,
            response.task_id,
            response.videos,
            response.usage,
        ),
        facts,
        call.now_ms,
    )
}

pub(crate) async fn retrieve<H: ProtocolBackend + ?Sized>(
    handler: &H,
    call: Call<'_>,
) -> Result<ServerReply, ServerError> {
    let task = video_task(handler, call.param(), &call).await?;
    Ok(ServerReply::ok(task_object(&task)))
}

pub(crate) async fn content<H: ProtocolBackend + ?Sized>(
    handler: &H,
    call: Call<'_>,
) -> Result<ServerReply, ServerError> {
    if let Some(variant) = opt_str(&call.query, "variant", "")? {
        match variant {
            "video" => {}
            "thumbnail" | "spritesheet" => {
                return Err(ServerError::unsupported_value(
                    "variant",
                    VIDEO_CONTENT_PARAMS[0].reason,
                ))
            }
            other => {
                return Err(ServerError::invalid_value(
                    "variant",
                    format!("`{other}` is not a video variant."),
                ))
            }
        }
    }
    let id = call.param();
    let task = video_task(handler, id, &call).await?;
    if task.state != VideoTaskState::Completed {
        return Err(not_ready(id, task.state));
    }
    let video = task.videos.first().ok_or_else(|| {
        ServerError::bad_gateway("invalid_response", "AICC recorded no video for this task.")
    })?;
    let mut reader = stream_output(handler, &video.resource, &call.ctx).await?;
    if reader.content_type.is_none() {
        reader.content_type = Some(
            video
                .media_type
                .clone()
                .unwrap_or_else(|| "video/mp4".into()),
        );
    }
    Ok(ServerReply {
        status: StatusCode::OK,
        headers: Vec::new(),
        body: ReplyBody::Stream(reader),
    })
}

async fn video_task<H: ProtocolBackend + ?Sized>(
    handler: &H,
    id: &str,
    call: &Call<'_>,
) -> Result<VideoTask, ServerError> {
    handler
        .video_task(id, call.ctx.clone())
        .await
        .map_err(|error| rpc_error(&error, RequestFacts::default(), call.now_ms))?
        .ok_or_else(|| video_not_found(id))
}

pub(crate) fn video_not_found(id: &str) -> ServerError {
    ServerError::new(
        StatusCode::NOT_FOUND,
        INVALID_REQUEST_ERROR,
        "video_not_found",
        format!("Video with id '{id}' not found."),
    )
}

fn not_ready(id: &str, state: VideoTaskState) -> ServerError {
    ServerError::new(
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST_ERROR,
        "video_not_ready",
        format!(
            "Video '{id}' is {}; its content is available once it is completed.",
            status_name(state)
        ),
    )
}

fn status_name(state: VideoTaskState) -> &'static str {
    match state {
        VideoTaskState::Queued => "queued",
        VideoTaskState::InProgress => "in_progress",
        VideoTaskState::Completed => "completed",
        VideoTaskState::Failed => "failed",
    }
}

/// What the caller asked for, reported until the video says otherwise.
#[derive(Clone, Copy, Debug, Default)]
struct Requested {
    seconds: Option<f64>,
    size: Option<VideoSize>,
}

type Started = (
    AiMethodStatus,
    Option<AiccError>,
    String,
    Vec<GeneratedVideo>,
    Option<AiUsage>,
);

/// The `video` object of a call that started (or finished) a video. A call
/// that failed at once is an error, not a failed video.
fn started(
    model: &str,
    prompt: Option<&str>,
    requested: Requested,
    (status, error, task_id, videos, _usage): Started,
    facts: RequestFacts<'_>,
    now_ms: u64,
) -> Result<ServerReply, ServerError> {
    let state = match status {
        AiMethodStatus::Running => VideoTaskState::InProgress,
        AiMethodStatus::Succeeded => VideoTaskState::Completed,
        AiMethodStatus::Failed => {
            return Err(match &error {
                Some(error) => aicc_error(error, facts, now_ms),
                None => ServerError::bad_gateway(
                    "provider_error",
                    format!("AICC task {task_id} failed without an error."),
                ),
            })
        }
    };
    let task = VideoTask {
        task_id,
        model: model.to_string(),
        state,
        created_at_ms: now_ms,
        videos,
        error: None,
    };
    let mut object = task_object(&task);
    if let Some(prompt) = prompt {
        object["prompt"] = json!(prompt);
    }
    if object["seconds"].is_null() {
        if let Some(seconds) = requested.seconds {
            object["seconds"] = json!(format!("{seconds:.0}"));
        }
    }
    if object["size"].is_null() {
        if let Some(VideoSize::Exact(size)) = requested.size {
            object["size"] = json!(format!("{}x{}", size.width, size.height));
        }
    }
    if state == VideoTaskState::Completed {
        object["completed_at"] = json!(now_ms / 1000);
    }
    Ok(ServerReply::ok(object))
}

/// A `video` object from an AICC task. `seconds` and `size` come from the
/// finished video; AICC does not keep the request with the task, so
/// `prompt` is `null` here.
fn task_object(task: &VideoTask) -> Value {
    let video = task.videos.first();
    let metadata = video.map(|video| {
        video
            .measured_metadata
            .clone()
            .unwrap_or_else(|| video.provider_metadata.clone())
    });
    let seconds = metadata
        .as_ref()
        .and_then(|metadata| metadata.duration_seconds)
        .map(|seconds| format!("{:.0}", seconds.round()));
    let size = metadata
        .as_ref()
        .and_then(|metadata| Some(format!("{}x{}", metadata.width?, metadata.height?)));
    let error = task
        .error
        .as_ref()
        .map(|error| json!({"code": error.code.as_str(), "message": error.message}));
    let error = match (task.state, error) {
        (VideoTaskState::Failed, None) => {
            Some(json!({"code": "provider_error", "message": "The video job failed."}))
        }
        (_, error) => error,
    };
    json!({
        "id": task.task_id,
        "object": "video",
        "model": task.model,
        "status": status_name(task.state),
        "progress": if task.state == VideoTaskState::Completed { 100 } else { 0 },
        "created_at": task.created_at_ms / 1000,
        "completed_at": null,
        "expires_at": null,
        "prompt": null,
        "seconds": seconds,
        "size": size,
        "remixed_from_video_id": null,
        "error": error,
    })
}

#[cfg(test)]
#[path = "openai_video_tests.rs"]
mod tests;
