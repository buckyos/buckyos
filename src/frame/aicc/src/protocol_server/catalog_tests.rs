//! Keeps the "协议服务端" section of `src/frame/aicc/protocol_clients.md` in step
//! with the registered endpoints, parameter rules, finish reasons and error
//! table. Changing any of them fails this test until the document is
//! regenerated:
//!
//! ```bash
//! AICC_UPDATE_SERVER_CATALOG_DOC=1 cargo test -p aicc protocol_server_catalog_document_matches_the_registry
//! ```

use super::anthropic::{MESSAGES_PARAMS, MODELS_QUERY_PARAMS, STOP_REASONS};
use super::openai::{
    ParamKind, ParamRule, CHAT_COMPLETIONS_PARAMS, EMBEDDINGS_PARAMS, FINISH_REASONS,
};
use super::openai_media::{
    AUDIO_SPEECH_PARAMS, AUDIO_TRANSCRIPTIONS_PARAMS, IMAGES_EDITS_PARAMS,
    IMAGES_GENERATIONS_PARAMS,
};
use super::openai_video::{
    VIDEOS_EDITS_PARAMS, VIDEOS_EXTENSIONS_PARAMS, VIDEOS_PARAMS, VIDEO_CONTENT_PARAMS,
};
use super::{anthropic_error_type, error_class, ServerError, ALL_ERROR_CODES, ENDPOINTS};
use http::{Method, StatusCode};

/// Every parameter table, in document order.
const PARAM_TABLES: &[(&str, &[ParamRule])] = &[
    ("OpenAI Chat Completions 参数", CHAT_COMPLETIONS_PARAMS),
    ("OpenAI Embeddings 参数", EMBEDDINGS_PARAMS),
    ("OpenAI Images generations 参数", IMAGES_GENERATIONS_PARAMS),
    ("OpenAI Images edits 参数（`multipart/form-data`）", IMAGES_EDITS_PARAMS),
    ("OpenAI Audio speech 参数", AUDIO_SPEECH_PARAMS),
    ("OpenAI Audio transcriptions 参数（`multipart/form-data`）", AUDIO_TRANSCRIPTIONS_PARAMS),
    ("OpenAI Videos 参数（JSON 或 `multipart/form-data`）", VIDEOS_PARAMS),
    ("OpenAI Videos edits 参数", VIDEOS_EDITS_PARAMS),
    ("OpenAI Videos extensions 参数", VIDEOS_EXTENSIONS_PARAMS),
    ("OpenAI Video content 查询参数", VIDEO_CONTENT_PARAMS),
    ("Anthropic Messages 参数", MESSAGES_PARAMS),
    ("Anthropic Models 查询参数", MODELS_QUERY_PARAMS),
];
use std::collections::{BTreeSet, HashSet};

const BEGIN: &str = "<!-- BEGIN GENERATED SERVERS -->";
const END: &str = "<!-- END GENERATED SERVERS -->";

fn kind_label(kind: ParamKind) -> &'static str {
    match kind {
        ParamKind::Mapped => "映射",
        ParamKind::DefaultOnly => "只接受默认值",
        ParamKind::Ignored => "接受，不使用",
        ParamKind::Refused => "拒绝（只接受不写或 `null`）",
    }
}

fn render_params(title: &str, rules: &[ParamRule], lines: &mut Vec<String>) {
    lines.push(format!("### {title}"));
    lines.push(String::new());
    lines.push("| 参数 | 处理 | 说明 |".to_owned());
    lines.push("| --- | --- | --- |".to_owned());
    for rule in rules {
        lines.push(format!(
            "| `{}` | {} | {} |",
            rule.name,
            kind_label(rule.kind),
            rule.doc
        ));
    }
    lines.push(String::new());
}

fn render() -> Vec<String> {
    let mut lines = vec![
        "### 入口".to_owned(),
        String::new(),
        "| 协议族 | 方法 | 路径 | AICC 方法 | API 类型 |".to_owned(),
        "| --- | --- | --- | --- | --- |".to_owned(),
    ];
    for endpoint in ENDPOINTS {
        let api_types = if endpoint.api_types.is_empty() {
            "—".to_owned()
        } else {
            endpoint
                .api_types
                .iter()
                .map(|api_type| {
                    format!(
                        "`{}`",
                        serde_json::to_value(api_type).unwrap().as_str().unwrap()
                    )
                })
                .collect::<Vec<_>>()
                .join("、")
        };
        let methods = if endpoint.aicc_methods.is_empty() {
            "调用方自己的视频任务".to_owned()
        } else {
            endpoint
                .aicc_methods
                .iter()
                .map(|method| {
                    if endpoint.method == Method::GET {
                        format!("`{method}`（`view: provider`）")
                    } else {
                        format!("`{method}`")
                    }
                })
                .collect::<Vec<_>>()
                .join("、")
        };
        lines.push(format!(
            "| `{}` | `{}` | `{}` | {methods} | {api_types} |",
            endpoint.family.name(),
            endpoint.method,
            endpoint.full_path()
        ));
    }
    lines.push(String::new());
    for (title, rules) in PARAM_TABLES {
        render_params(title, rules, &mut lines);
    }

    lines.push("### `finish_reason`".to_owned());
    lines.push(String::new());
    lines.push(
        "AICC 的 `finish_reason` 是 Provider 的原值，按下表不分大小写换成 OpenAI 的值；表外的值是 `stop`。有工具调用时 `stop` 写成 `tool_calls`，没有时 `tool_calls` 写成 `stop`。"
            .to_owned(),
    );
    lines.push(String::new());
    lines.push("| AICC | OpenAI |".to_owned());
    lines.push("| --- | --- |".to_owned());
    for (from, to) in FINISH_REASONS {
        lines.push(format!("| `{from}` | `{to}` |"));
    }
    lines.push(String::new());

    lines.push("### `stop_reason`（Anthropic）".to_owned());
    lines.push(String::new());
    lines.push(
        "AICC 的 `finish_reason` 按下表不分大小写换成 Anthropic 的值；表外的值是 `end_turn`。有工具调用时 `end_turn` 写成 `tool_use`，没有时 `tool_use` 写成 `end_turn`。`stop_sequence` 总是 `null`。"
            .to_owned(),
    );
    lines.push(String::new());
    lines.push("| AICC | Anthropic |".to_owned());
    lines.push("| --- | --- |".to_owned());
    for (from, to) in STOP_REASONS {
        lines.push(format!("| `{from}` | `{to}` |"));
    }
    lines.push(String::new());

    lines.push("### 错误".to_owned());
    lines.push(String::new());
    lines.push(
        "OpenAI 族的错误体是 `{\"error\": {\"message\", \"type\", \"param\", \"code\"}}`，下面两张表的 `type`、`code` 指它。Anthropic 族的 HTTP 状态相同，错误体是 `{\"type\": \"error\", \"error\": {\"type\", \"message\"}}`，`type` 按状态取（见最后一张表）。服务端自己的错误："
            .to_owned(),
    );
    lines.push(String::new());
    lines.push("| 情况 | HTTP | `type` | `code` |".to_owned());
    lines.push("| --- | --- | --- | --- |".to_owned());
    let own = [
        (
            "没有 `Authorization: Bearer`（Anthropic 族也可以用 `x-api-key`）",
            ServerError::missing_api_key(),
        ),
        (
            "不是 `bkai_` API Token；token 无效、已撤销或已过期",
            ServerError::invalid_api_key(""),
        ),
        (
            "路径不存在",
            ServerError::unknown_url(&Method::GET, "/kapi/aicc/openai/v1/x"),
        ),
        (
            "方法不对（带 `Allow`）",
            ServerError::method_not_allowed(&Method::GET, "", "POST".to_owned()),
        ),
        ("请求体超过 32 MiB", ServerError::payload_too_large(0)),
        (
            "请求体不是 JSON 对象，或不是端点要的 `multipart/form-data`",
            ServerError::invalid_body(""),
        ),
        ("缺少必填参数", ServerError::missing_parameter("")),
        ("参数类型不对", ServerError::invalid_type("", "")),
        ("参数取值不合法", ServerError::invalid_value("", "")),
        (
            "不认识的参数（任何一层）",
            ServerError::unknown_parameter(""),
        ),
        ("拒绝的参数", ServerError::unsupported_parameter("", "")),
        (
            "只接受默认值的参数取了别的值",
            ServerError::unsupported_value("", ""),
        ),
        ("`stream: true`", ServerError::stream_not_supported()),
        (
            "`model` 不是精确模型名（含用途名）",
            ServerError::model_not_found(""),
        ),
        (
            "结果无法用这个协议表达（媒体输出、产物形式的 embedding、没有分段时间的转写）",
            ServerError::bad_gateway("unsupported_output", ""),
        ),
        (
            "要立即返回的调用得到 `running`",
            ServerError::bad_gateway("unexpected_running", ""),
        ),
        (
            "结果（图片、音频、视频）读不回来",
            ServerError::bad_gateway("output_unavailable", ""),
        ),
        (
            "`voice` 是调用者不能用的个人音色（API Token 和跨 Zone 登录现在都没有个人音色）",
            ServerError::new(StatusCode::BAD_REQUEST, "invalid_request_error", "voice_unavailable", ""),
        ),
        (
            "视频 id 不存在、不是调用方的或不是视频任务",
            super::openai_video::video_not_found(""),
        ),
        (
            "视频还没完成就取内容或拿来编辑、延长",
            ServerError::new(StatusCode::BAD_REQUEST, "invalid_request_error", "video_not_ready", ""),
        ),
    ];
    for (case, error) in own {
        lines.push(format!(
            "| {case} | {} | `{}` | `{}` |",
            error.status.as_u16(),
            error.error_type,
            error.code.as_deref().unwrap_or("null")
        ));
    }
    lines.push(String::new());
    lines.push("AICC 错误码：".to_owned());
    lines.push(String::new());
    lines.push("| AICC 错误码 | HTTP | `type` | `code` | 说明 |".to_owned());
    lines.push("| --- | --- | --- | --- | --- |".to_owned());
    for code in ALL_ERROR_CODES {
        let class = error_class(*code);
        lines.push(format!(
            "| `{}` | {} | `{}` | `{}` | {} |",
            code.as_str(),
            class.status.as_u16(),
            class.error_type,
            class.code,
            class.note
        ));
    }
    lines.push(String::new());
    lines.push("Anthropic 族的错误 `type`：".to_owned());
    lines.push(String::new());
    lines.push("| HTTP | `type` |".to_owned());
    lines.push("| --- | --- |".to_owned());
    for status in [400, 401, 402, 403, 404, 413, 429, 500, 502, 503, 504] {
        lines.push(format!(
            "| {status} | `{}` |",
            anthropic_error_type(StatusCode::from_u16(status).unwrap())
        ));
    }
    lines.push(String::new());
    lines.push("其它 4xx 是 `invalid_request_error`，其它 5xx 是 `api_error`。".to_owned());
    lines
}

#[test]
fn protocol_server_catalog_document_matches_the_registry() {
    let routes = ENDPOINTS
        .iter()
        .map(|endpoint| (endpoint.method.as_str(), endpoint.full_path()))
        .collect::<BTreeSet<_>>();
    assert_eq!(routes.len(), ENDPOINTS.len(), "an endpoint is listed twice");
    for (_, rules) in PARAM_TABLES {
        let names = rules.iter().map(|rule| rule.name).collect::<BTreeSet<_>>();
        assert_eq!(names.len(), rules.len(), "a parameter is listed twice");
        for rule in rules.iter() {
            assert!(!rule.doc.is_empty(), "{} needs a description", rule.name);
            assert_eq!(
                rule.kind == ParamKind::Mapped || rule.kind == ParamKind::Ignored,
                rule.reason.is_empty(),
                "{}: refused and default-only parameters need a reason, the others none",
                rule.name
            );
        }
    }
    let codes = ALL_ERROR_CODES.iter().collect::<HashSet<_>>();
    assert_eq!(
        codes.len(),
        ALL_ERROR_CODES.len(),
        "an error code is listed twice"
    );

    let rendered = render();
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/protocol_clients.md"
    );
    let document = std::fs::read_to_string(path).unwrap();
    let (head, rest) = document
        .split_once(BEGIN)
        .expect("protocol_clients.md needs the generated servers section");
    let (section, tail) = rest.split_once(END).unwrap();
    if std::env::var("AICC_UPDATE_SERVER_CATALOG_DOC").is_ok_and(|value| value == "1") {
        std::fs::write(
            path,
            format!("{head}{BEGIN}\n{}\n{END}{tail}", rendered.join("\n")),
        )
        .unwrap();
        return;
    }
    let documented = section
        .trim_matches('\n')
        .lines()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    assert_eq!(
        rendered, documented,
        "run with AICC_UPDATE_SERVER_CATALOG_DOC=1"
    );
}
