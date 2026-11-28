//! Keeps the "协议服务端" section of `doc/aicc/protocol_clients.md` in step
//! with the registered endpoints, parameter rules, finish reasons and error
//! table. Changing any of them fails this test until the document is
//! regenerated:
//!
//! ```bash
//! AICC_UPDATE_SERVER_CATALOG_DOC=1 cargo test -p aicc protocol_server_catalog_document_matches_the_registry
//! ```

use super::openai::{
    ParamKind, ParamRule, CHAT_COMPLETIONS_PARAMS, EMBEDDINGS_PARAMS, FINISH_REASONS,
};
use super::{error_class, ServerError, ALL_ERROR_CODES, ENDPOINTS};
use http::Method;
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
        let api_type = endpoint.api_type.map_or("—".to_owned(), |api_type| {
            format!(
                "`{}`",
                serde_json::to_value(api_type).unwrap().as_str().unwrap()
            )
        });
        let method = if endpoint.method == Method::GET {
            format!("`{}`（`view: provider`）", endpoint.aicc_method)
        } else {
            format!("`{}`", endpoint.aicc_method)
        };
        lines.push(format!(
            "| `{}` | `{}` | `{}{}` | {method} | {api_type} |",
            endpoint.family, endpoint.method, endpoint.base_path, endpoint.path
        ));
    }
    lines.push(String::new());
    render_params("Chat Completions 参数", CHAT_COMPLETIONS_PARAMS, &mut lines);
    render_params("Embeddings 参数", EMBEDDINGS_PARAMS, &mut lines);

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

    lines.push("### 错误".to_owned());
    lines.push(String::new());
    lines.push(
        "错误体是 `{\"error\": {\"message\", \"type\", \"param\", \"code\"}}`。服务端自己的错误："
            .to_owned(),
    );
    lines.push(String::new());
    lines.push("| 情况 | HTTP | `type` | `code` |".to_owned());
    lines.push("| --- | --- | --- | --- |".to_owned());
    let own = [
        (
            "没有 `Authorization: Bearer`",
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
        ("请求体不是 JSON 对象", ServerError::invalid_body("")),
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
            "结果无法用这个协议表达（媒体输出、产物形式的 embedding、`running`）",
            ServerError::bad_gateway("unsupported_output", ""),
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
    lines
}

#[test]
fn protocol_server_catalog_document_matches_the_registry() {
    let routes = ENDPOINTS
        .iter()
        .map(|endpoint| (endpoint.method.as_str(), endpoint.full_path()))
        .collect::<BTreeSet<_>>();
    assert_eq!(routes.len(), ENDPOINTS.len(), "an endpoint is listed twice");
    for rules in [CHAT_COMPLETIONS_PARAMS, EMBEDDINGS_PARAMS] {
        let names = rules.iter().map(|rule| rule.name).collect::<BTreeSet<_>>();
        assert_eq!(names.len(), rules.len(), "a parameter is listed twice");
        for rule in rules {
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
        "/../../../doc/aicc/protocol_clients.md"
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
