//! The inference entry `/kapi/local-models/v1/*` (§4.9, §4.10): Bearer check, model lookup,
//! waiting for the engine, and a forwarder that does not translate protocols.

use crate::service::{derive_state, EntryError, Lease, LocalModels};
use buckyos_api::{
    engine_desc, model_unsupported_features, FEATURE_WEB_SEARCH, LOCAL_MODELS_INFER_PATH, LOCAL_MODELS_KNOWN_PROVIDER, LM_ERR_ENGINE_FAILED, LM_ERR_INVALID_API_KEY,
    LM_ERR_MODEL_NOT_INSTALLED, LM_ERR_UNSUPPORTED_ENDPOINT, LM_MAX_BODY_BYTES,
};
use buckyos_http_server::{ServerError, ServerErrorCode};
use bytes::{Bytes, BytesMut};
use http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use serde_json::{json, Value};
use std::sync::Arc;

pub type HttpBody = BoxBody<Bytes, ServerError>;

fn full(body: impl Into<Bytes>) -> HttpBody {
    Full::new(body.into()).map_err(|never| match never {}).boxed()
}

fn json_response(status: StatusCode, value: &Value) -> Response<HttpBody> {
    let mut resp = Response::new(full(value.to_string()));
    *resp.status_mut() = status;
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    resp
}

pub fn error_response(e: &EntryError) -> Response<HttpBody> {
    let body = json!({"error": {"code": e.code, "message": e.message, "type": e.kind()}});
    let mut resp = json_response(StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), &body);
    if let Some(secs) = e.retry_after {
        resp.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(secs));
    }
    resp
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| token.trim())
}

fn same_key(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn read_body(body: HttpBody, declared: Option<u64>) -> Result<Bytes, EntryError> {
    let too_large = || EntryError::new(413, "request_too_large", format!("the request body is over {LM_MAX_BODY_BYTES} bytes"));
    if declared.is_some_and(|len| len > LM_MAX_BODY_BYTES as u64) {
        return Err(too_large());
    }
    let mut body = body;
    let mut buf = BytesMut::new();
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|e| EntryError::new(400, "invalid_request", format!("reading the request failed: {}", e.msg())))?;
        if let Ok(data) = frame.into_data() {
            if buf.len() + data.len() > LM_MAX_BODY_BYTES {
                return Err(too_large());
            }
            buf.extend_from_slice(&data);
        }
    }
    Ok(buf.freeze())
}

/// The model a request names: the JSON body field, or the multipart form field of the same name.
pub fn requested_model(headers: &HeaderMap, body: &[u8], field: &str) -> Option<String> {
    let content_type = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    if content_type.to_ascii_lowercase().starts_with("multipart/form-data") {
        let boundary = content_type
            .split(';')
            .filter_map(|p| p.trim().split_once('='))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case("boundary"))
            .map(|(_, v)| v.trim().trim_matches('"').to_string())?;
        return multipart_field(body, &boundary, field);
    }
    let value: Value = serde_json::from_slice(body).ok()?;
    value.get(field)?.as_str().map(str::to_string)
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from > haystack.len() {
        return None;
    }
    haystack[from..].windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

fn multipart_field(body: &[u8], boundary: &str, field: &str) -> Option<String> {
    let delimiter = format!("--{boundary}");
    let mut pos = find(body, delimiter.as_bytes(), 0)? + delimiter.len();
    loop {
        if body.get(pos..pos + 2) == Some(b"--") {
            return None;
        }
        let headers_start = find(body, b"\r\n", pos)? + 2;
        let headers_end = find(body, b"\r\n\r\n", headers_start)?;
        let next = find(body, format!("\r\n{delimiter}").as_bytes(), headers_end + 4)?;
        let headers = String::from_utf8_lossy(&body[headers_start..headers_end]);
        let named = headers.lines().any(|line| {
            let line = line.to_ascii_lowercase();
            line.starts_with("content-disposition:")
                && line.split(';').any(|p| {
                    let p = p.trim();
                    p == format!("name=\"{field}\"") || p == format!("name={field}")
                })
        });
        if named {
            return String::from_utf8(body[headers_end + 4..next].to_vec()).ok().map(|s| s.trim().to_string());
        }
        pos = next + 2 + delimiter.len();
    }
}

const HOP_BY_HOP: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

/// Why a request did not reach its engine.
enum Forward {
    /// Nothing listens on the engine port (it exited): the request may wait for the restart.
    Refused(EntryError),
    Failed(EntryError),
}

impl Forward {
    fn into_error(self) -> EntryError {
        match self {
            Forward::Refused(e) | Forward::Failed(e) => e,
        }
    }
}

fn skip_request_header(name: &str) -> bool {
    HOP_BY_HOP.contains(&name) || name == "authorization" || name == "host" || name == "content-length"
}

impl LocalModels {
    /// Serves one request under `/kapi/local-models/v1`.
    pub async fn serve_entry(self: &Arc<Self>, req: http::Request<HttpBody>) -> Response<HttpBody> {
        match self.entry(req).await {
            Ok(resp) => resp,
            Err(e) => error_response(&e),
        }
    }

    async fn entry(self: &Arc<Self>, req: http::Request<HttpBody>) -> Result<Response<HttpBody>, EntryError> {
        let (parts, body) = req.into_parts();
        let path = parts.uri.path().strip_prefix(LOCAL_MODELS_INFER_PATH).unwrap_or("").to_string();
        let key = self.settings().api_key;
        if !bearer(&parts.headers).is_some_and(|given| !key.is_empty() && same_key(given, &key)) {
            return Err(EntryError::new(401, LM_ERR_INVALID_API_KEY, "the API key is not valid for local models"));
        }
        if parts.method == Method::GET && (path == "/models" || path == "/models/") {
            return self.list_models().await;
        }
        if parts.method != Method::POST {
            return Err(EntryError::new(404, LM_ERR_UNSUPPORTED_ENDPOINT, format!("{} {path} is not an inference endpoint", parts.method)));
        }
        let declared = parts.headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
        let body = read_body(body, declared).await?;
        let Some(model) = requested_model(&parts.headers, &body, "model") else {
            return Err(EntryError::new(400, "invalid_request", "the request names no model"));
        };
        let model: String = model.chars().take(128).collect();
        let snap = self
            .snapshot(self.config.poll)
            .await
            .map_err(|e| EntryError::new(503, "service_unavailable", format!("model state unavailable: {e}")))?;
        let Some(spec) = snap.served_name(&model) else {
            return Err(EntryError::new(404, LM_ERR_MODEL_NOT_INSTALLED, format!("no installed model is named `{model}`")));
        };
        let section = spec.model.as_ref().unwrap();
        let engine_path = engine_desc(&section.engine)
            .filter(|e| e.protocol_for_path(&path).is_some_and(|p| p.mode == section.mode))
            .map(|e| e.engine_path(&path));
        let Some(engine_path) = engine_path else {
            return Err(EntryError::new(
                404,
                LM_ERR_UNSUPPORTED_ENDPOINT,
                format!("{model} runs on {} which does not serve {path}", section.engine),
            ));
        };
        let app_id = spec.app_id.clone();
        drop(snap);
        let deadline = self.request_deadline();
        let lease = self.acquire(&app_id, deadline).await?;
        match self.forward(lease, &parts, &engine_path, body.clone()).await {
            // The engine went away after it was ready: the node starts it again, so the request waits once more.
            Err(Forward::Refused(_)) => {
                let lease = self.acquire(&app_id, deadline).await?;
                self.forward(lease, &parts, &engine_path, body).await.map_err(Forward::into_error)
            }
            other => other.map_err(Forward::into_error),
        }
    }

    async fn forward(
        self: &Arc<Self>,
        lease: Lease,
        parts: &http::request::Parts,
        path: &str,
        body: Bytes,
    ) -> Result<Response<HttpBody>, Forward> {
        let query = parts.uri.query().map(|q| format!("?{q}")).unwrap_or_default();
        let url = format!("http://127.0.0.1:{}{path}{query}", lease.port);
        let mut headers = reqwest::header::HeaderMap::new();
        for (name, value) in parts.headers.iter() {
            if !skip_request_header(name.as_str()) {
                headers.append(name.clone(), value.clone());
            }
        }
        if let Ok(value) = HeaderValue::from_str(&format!("Bearer {}", lease.engine_key)) {
            headers.insert(header::AUTHORIZATION, value);
        }
        let sent = self.http.request(parts.method.clone(), &url).headers(headers).body(body).send().await;
        let upstream = match sent {
            Ok(resp) => resp,
            Err(e) => {
                let name = lease.served_name.clone();
                let refused = e.is_connect();
                log::warn!("{name}: forwarding to port {} failed: {}", lease.port, e.without_url());
                let error = EntryError::new(502, LM_ERR_ENGINE_FAILED, format!("the engine of {name} did not answer"));
                if refused {
                    self.engine_unreachable(&lease.app_id);
                    return Err(Forward::Refused(error));
                }
                return Err(Forward::Failed(error));
            }
        };
        let upstream: http::Response<reqwest::Body> = upstream.into();
        let (up_parts, up_body) = upstream.into_parts();
        let mut resp = Response::builder().status(up_parts.status);
        for (name, value) in up_parts.headers.iter() {
            if !HOP_BY_HOP.contains(&name.as_str()) {
                resp = resp.header(name, value);
            }
        }
        // The lease (a concurrency slot, the idle timer) lasts until the response is fully sent or dropped.
        let body = up_body
            .map_frame(move |frame| {
                let _hold = &lease;
                frame
            })
            .map_err(|e| ServerError::new(ServerErrorCode::StreamError, format!("engine response: {}", e.without_url())))
            .boxed();
        resp.body(body)
            .map_err(|e| Forward::Failed(EntryError::new(502, LM_ERR_ENGINE_FAILED, format!("bad engine response: {e}"))))
    }

    async fn list_models(&self) -> Result<Response<HttpBody>, EntryError> {
        let snap = self
            .snapshot(self.config.poll)
            .await
            .map_err(|e| EntryError::new(503, "service_unavailable", format!("model state unavailable: {e}")))?;
        let mut data = Vec::new();
        for spec in snap.served() {
            let m = spec.model.as_ref().unwrap();
            let state = {
                let st = self.state.lock().unwrap();
                derive_state(spec, snap.instance(spec), st.models.get(&spec.app_id))
            };
            let engine = engine_desc(&m.engine);
            let protocols: Vec<Value> = engine
                .map(|e| {
                    e.protocols_for_mode(m.mode)
                        .map(|p| json!({"client": p.client, "api_type": p.api_type, "path": p.path}))
                        .collect()
                })
                .unwrap_or_default();
            let unsupported = engine
                .map(|e| model_unsupported_features(e, &m.format, m.mode, &m.files))
                .unwrap_or_else(|| vec![FEATURE_WEB_SEARCH.to_string()]);
            data.push(json!({
                "id": m.served_name,
                "object": "model",
                "created": 0,
                "owned_by": LOCAL_MODELS_KNOWN_PROVIDER,
                // llama-server splits the context across its slots: this is what one request gets.
                "context_length": m.ctx_size / m.parallel.max(1),
                "buckyos": {
                    "app_id": spec.app_id,
                    "catalog": m.catalog,
                    "variant": m.variant,
                    "mode": m.mode,
                    "engine": m.engine,
                    "protocols": protocols,
                    "unsupported_features": unsupported,
                    "state": state,
                },
            }));
        }
        Ok(json_response(StatusCode::OK, &json!({"object": "list", "data": data})))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_model_from_json_and_multipart() {
        let mut headers = HeaderMap::new();
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
        assert_eq!(requested_model(&headers, br#"{"model":"qwen3.5-4b","messages":[]}"#, "model").as_deref(), Some("qwen3.5-4b"));
        assert_eq!(requested_model(&headers, br#"{"messages":[]}"#, "model"), None);

        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("multipart/form-data; boundary=XyZ"));
        let body = b"--XyZ\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF\0\0model\r\n--XyZ\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nwhisper-small\r\n--XyZ--\r\n";
        assert_eq!(requested_model(&headers, body, "model").as_deref(), Some("whisper-small"));
        let no_model = b"--XyZ\r\nContent-Disposition: form-data; name=\"file\"\r\n\r\nabc\r\n--XyZ--\r\n";
        assert_eq!(requested_model(&headers, no_model, "model"), None);
    }

    #[test]
    fn checks_bearer_keys() {
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer abc"));
        assert_eq!(bearer(&headers), Some("abc"));
        assert!(same_key("abc", "abc") && !same_key("abc", "abd") && !same_key("abc", "ab"));
    }
}
