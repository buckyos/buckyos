use super::super::tests::{body_bytes, json_body, json_headers, multipart, send, FakeAicc, NOW_MS};
use super::*;
use buckyos_api::{ai_methods, AiccErrorCode, VideoMetadata};
use http::Method;
use serde_json::json;

const VIDEO_MODEL: &str = "sora-2@openai-main";
const VIDEOS: &str = "/kapi/aicc/openai/v1/videos";
const VIDEO_URL: &str = "https://cdn.example/v.mp4";

fn running(fake: &FakeAicc, method: &str, task_id: &str) {
    fake.respond(method, json!({"task_id": task_id, "status": "running"}));
}

fn finished(task_id: &str, state: VideoTaskState) -> VideoTask {
    let mut video = GeneratedVideo::new(
        ResourceRef::url(VIDEO_URL.into(), None),
        Some("video/mp4".into()),
    );
    video.provider_metadata = VideoMetadata {
        duration_seconds: Some(8.0),
        width: Some(1280),
        height: Some(720),
        ..VideoMetadata::default()
    };
    VideoTask {
        task_id: task_id.to_string(),
        model: VIDEO_MODEL.to_string(),
        state,
        created_at_ms: 1_000_000,
        videos: if state == VideoTaskState::Completed {
            vec![video]
        } else {
            Vec::new()
        },
        error: None,
    }
}

#[tokio::test]
async fn creating_a_video_starts_an_aicc_task_whose_id_is_the_video_id() {
    let fake = FakeAicc::default();
    running(&fake, ai_methods::VIDEO_GENERATE, "task-v1");
    let (headers, body) = multipart(&[
        ("model", None, VIDEO_MODEL.as_bytes()),
        ("prompt", None, b"a fox runs"),
        ("seconds", None, b"8"),
        ("size", None, b"1280x720"),
        (
            "input_reference",
            Some(("first.png", "image/png")),
            b"frame",
        ),
    ]);
    let reply = send(&fake, Method::POST, VIDEOS, &headers, &body).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(
        reply.json(),
        &json!({
            "id": "task-v1", "object": "video", "model": VIDEO_MODEL, "status": "in_progress",
            "progress": 0, "created_at": NOW_MS / 1000, "completed_at": null, "expires_at": null,
            "prompt": "a fox runs", "seconds": "8", "size": "1280x720",
            "remixed_from_video_id": null, "error": null
        })
    );
    let (request, _) = fake
        .requests::<VideoGenerateRequest>(ai_methods::VIDEO_GENERATE)
        .remove(0);
    assert_eq!(request.prompt.as_deref(), Some("a fox runs"));
    let output = request.output.unwrap();
    assert_eq!(output.duration_seconds, Some(8.0));
    assert_eq!(output.size, Some(VideoSize::exact(1280, 720)));
    assert_eq!(
        request.conditions,
        vec![VideoCondition::Keyframe {
            id: "input_reference".into(),
            resource: ResourceRef::base64("image/png".into(), "ZnJhbWU=".into()),
            position: KeyframePosition::Start,
        }]
    );

    // JSON with an image URL works the same; a file id does not.
    let reply = send(
        &fake,
        Method::POST,
        VIDEOS,
        &json_headers(),
        &json_body(json!({"model": VIDEO_MODEL, "prompt": "p",
            "input_reference": {"image_url": "data:image/png;base64,iVBORw0KGgo="}})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    for (body, param, code) in [
        (
            json!({"model": VIDEO_MODEL, "prompt": "p", "input_reference": {"file_id": "file-1"}}),
            "input_reference.file_id",
            "unsupported_parameter",
        ),
        (
            json!({"model": VIDEO_MODEL, "prompt": "p", "seconds": "0"}),
            "seconds",
            "invalid_value",
        ),
        (
            json!({"model": VIDEO_MODEL, "prompt": "p", "size": "720p"}),
            "size",
            "invalid_value",
        ),
        (
            json!({"model": VIDEO_MODEL, "prompt": "p", "remix_video_id": "x"}),
            "remix_video_id",
            "unknown_parameter",
        ),
        (
            json!({"model": VIDEO_MODEL}),
            "prompt",
            "missing_required_parameter",
        ),
    ] {
        let reply = send(
            &fake,
            Method::POST,
            VIDEOS,
            &json_headers(),
            &json_body(body),
        )
        .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{:?}", reply.body);
        assert_eq!(reply.json()["error"]["param"], param);
        assert_eq!(reply.json()["error"]["code"], code);
    }

    // A call that fails at once is an HTTP error, not a failed video.
    fake.fail_next(AiccError::new(AiccErrorCode::CreditInsufficient, "balance 0").to_krpc_error());
    let reply = send(
        &fake,
        Method::POST,
        VIDEOS,
        &json_headers(),
        &json_body(json!({"model": VIDEO_MODEL, "prompt": "p"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::PAYMENT_REQUIRED);
}

#[tokio::test]
async fn a_video_is_polled_and_downloaded_from_aicc() {
    let fake = FakeAicc::default();
    fake.add_output(VIDEO_URL, "video/mp4", b"MP4BYTES");
    fake.videos.lock().unwrap().insert(
        "task-v1".into(),
        finished("task-v1", VideoTaskState::InProgress),
    );
    let reply = send(
        &fake,
        Method::GET,
        &format!("{VIDEOS}/task-v1"),
        &json_headers(),
        b"",
    )
    .await;
    assert_eq!(reply.json()["status"], "in_progress");
    assert_eq!(reply.json()["created_at"], 1_000);
    let reply = send(
        &fake,
        Method::GET,
        &format!("{VIDEOS}/task-v1/content"),
        &json_headers(),
        b"",
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["error"]["code"], "video_not_ready");

    fake.videos.lock().unwrap().insert(
        "task-v1".into(),
        finished("task-v1", VideoTaskState::Completed),
    );
    let reply = send(
        &fake,
        Method::GET,
        &format!("{VIDEOS}/task-v1"),
        &json_headers(),
        b"",
    )
    .await;
    assert_eq!(reply.json()["status"], "completed");
    assert_eq!(reply.json()["progress"], 100);
    assert_eq!(reply.json()["seconds"], "8");
    assert_eq!(reply.json()["size"], "1280x720");
    let reply = send(
        &fake,
        Method::GET,
        &format!("{VIDEOS}/task-v1/content?variant=video"),
        &json_headers(),
        b"",
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        body_bytes(reply).await,
        ("video/mp4".to_string(), b"MP4BYTES".to_vec())
    );
    let reply = send(
        &fake,
        Method::GET,
        &format!("{VIDEOS}/task-v1/content?variant=thumbnail"),
        &json_headers(),
        b"",
    )
    .await;
    assert_eq!(reply.json()["error"]["code"], "unsupported_value");
    let reply = send(
        &fake,
        Method::GET,
        &format!("{VIDEOS}/task-v1/content?width=10"),
        &json_headers(),
        b"",
    )
    .await;
    assert_eq!(reply.json()["error"]["code"], "unknown_parameter");

    // Not the caller's, or not a video task: not found.
    let reply = send(
        &fake,
        Method::GET,
        &format!("{VIDEOS}/someone-else"),
        &json_headers(),
        b"",
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.json()["error"]["code"], "video_not_found");

    let mut failed = finished("task-v2", VideoTaskState::Failed);
    failed.error = Some(AiccError::new(
        AiccErrorCode::ProviderError,
        "moderation blocked",
    ));
    fake.videos.lock().unwrap().insert("task-v2".into(), failed);
    let reply = send(
        &fake,
        Method::GET,
        &format!("{VIDEOS}/task-v2"),
        &json_headers(),
        b"",
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json()["status"], "failed");
    assert_eq!(
        reply.json()["error"],
        json!({"code": "provider_error", "message": "moderation blocked"})
    );
}

#[tokio::test]
async fn edits_and_extensions_take_an_earlier_video_by_id() {
    let fake = FakeAicc::default();
    fake.videos.lock().unwrap().insert(
        "task-v1".into(),
        finished("task-v1", VideoTaskState::Completed),
    );
    running(&fake, ai_methods::VIDEO_EDIT, "task-e1");
    let reply = send(
        &fake,
        Method::POST,
        &format!("{VIDEOS}/edits"),
        &json_headers(),
        &json_body(json!({"prompt": "make it rain", "video": {"id": "task-v1"}})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(reply.json()["id"], "task-e1");
    assert_eq!(reply.json()["model"], VIDEO_MODEL);
    let (request, _) = fake
        .requests::<VideoEditRequest>(ai_methods::VIDEO_EDIT)
        .remove(0);
    assert_eq!(request.exact_model, VIDEO_MODEL);
    assert_eq!(request.video, ResourceRef::url(VIDEO_URL.into(), None));

    running(&fake, ai_methods::VIDEO_EXTEND, "task-x1");
    let (headers, body) = multipart(&[
        ("model", None, b"other-video@openai-main"),
        ("prompt", None, b"keep going"),
        ("seconds", None, b"4"),
        ("video", Some(("clip.mp4", "video/mp4")), b"clip"),
    ]);
    let reply = send(
        &fake,
        Method::POST,
        &format!("{VIDEOS}/extensions"),
        &headers,
        &body,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(reply.json()["seconds"], "4");
    let (request, _) = fake
        .requests::<VideoExtendRequest>(ai_methods::VIDEO_EXTEND)
        .remove(0);
    assert_eq!(request.exact_model, "other-video@openai-main");
    assert_eq!(request.duration_seconds, Some(4.0));
    assert_eq!(
        request.video,
        ResourceRef::base64("video/mp4".into(), "Y2xpcA==".into())
    );

    // The OpenAI SDK always sends a form, with the reference as `video[id]`.
    running(&fake, ai_methods::VIDEO_EDIT, "task-e2");
    let (headers, body) = multipart(&[("prompt", None, b"again"), ("video[id]", None, b"task-v1")]);
    let reply = send(&fake, Method::POST, &format!("{VIDEOS}/edits"), &headers, &body).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(reply.json()["id"], "task-e2");
    let (request, _) = fake
        .requests::<VideoEditRequest>(ai_methods::VIDEO_EDIT)
        .remove(1);
    assert_eq!(request.video, ResourceRef::url(VIDEO_URL.into(), None));

    // An upload names its model; an unfinished or unknown source is refused.
    let (headers, body) = multipart(&[
        ("prompt", None, b"p"),
        ("video", Some(("clip.mp4", "video/mp4")), b"clip"),
    ]);
    let reply = send(
        &fake,
        Method::POST,
        &format!("{VIDEOS}/edits"),
        &headers,
        &body,
    )
    .await;
    assert_eq!(reply.json()["error"]["param"], "model");
    fake.videos.lock().unwrap().insert(
        "task-v3".into(),
        finished("task-v3", VideoTaskState::Queued),
    );
    let reply = send(
        &fake,
        Method::POST,
        &format!("{VIDEOS}/edits"),
        &json_headers(),
        &json_body(json!({"prompt": "p", "video": {"id": "task-v3"}})),
    )
    .await;
    assert_eq!(reply.json()["error"]["code"], "video_not_ready");
    let reply = send(
        &fake,
        Method::POST,
        &format!("{VIDEOS}/extensions"),
        &json_headers(),
        &json_body(json!({"prompt": "p", "video": {"id": "nope"}})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}
