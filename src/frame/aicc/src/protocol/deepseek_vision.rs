use super::{HttpBody, HttpRequest, ProtocolError, ProtocolResultValue};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::Value;
use std::collections::BTreeSet;

const MAX_REQUEST_BYTES: usize = 48 * 1024 * 1024;
const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;
const MAX_TOTAL_IMAGE_BYTES: usize = 64 * 1024 * 1024;
const MAX_IMAGES: usize = 600;

pub(super) fn validate_request(request: &mut HttpRequest) -> ProtocolResultValue<()> {
    let HttpBody::Json(body) = &request.body else {
        return Err(ProtocolError::invalid_configuration(
            "DeepSeek Responses requires a JSON request",
        ));
    };
    request.max_request_bytes = Some(
        request
            .max_request_bytes
            .unwrap_or(MAX_REQUEST_BYTES)
            .min(MAX_REQUEST_BYTES),
    );
    let Some(input) = body["input"].as_array() else {
        return Ok(());
    };
    validate_tool_pairs(input)?;
    let mut count = 0;
    let mut total = 0;
    let mut longest = 0;
    for part in input.iter().flat_map(input_parts) {
        match part["type"].as_str() {
            Some("input_file") => {
                return Err(ProtocolError::invalid_request(
                    "DeepSeek vision requires an image and does not support input_file",
                ));
            }
            Some("input_image") => {}
            _ => continue,
        }
        count += 1;
        if count > MAX_IMAGES {
            return Err(ProtocolError::invalid_request(
                "DeepSeek accepts at most 600 images per request",
            ));
        }
        let url = part["image_url"]
            .as_str()
            .ok_or_else(|| ProtocolError::invalid_request("DeepSeek image is missing image_url"))?;
        let (size, edge) = image_facts(url)?;
        total = add_image_bytes(total, size)?;
        longest = longest.max(edge);
    }
    let max_edge = if count >= 15 { 4096 } else { 8192 };
    if longest > max_edge {
        return Err(ProtocolError::invalid_request(format!(
            "DeepSeek limits the longest edge of every image to {max_edge} pixels"
        )));
    }
    Ok(())
}

fn validate_tool_pairs(input: &[Value]) -> ProtocolResultValue<()> {
    let mut active = BTreeSet::new();
    let mut pending = BTreeSet::new();
    for item in input {
        let is_call = match item["type"].as_str() {
            Some("function_call") => true,
            Some("function_call_output") => false,
            _ => continue,
        };
        let id = item["call_id"]
            .as_str()
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| ProtocolError::invalid_request("DeepSeek tool item requires call_id"))?;
        if is_call {
            if pending.is_empty() {
                active.clear();
            }
            if !active.insert(id) {
                return Err(ProtocolError::invalid_request(
                    "DeepSeek function_call has a duplicate call_id in this round",
                ));
            }
            pending.insert(id);
        } else if !pending.remove(id) {
            return Err(ProtocolError::invalid_request(if active.contains(id) {
                "DeepSeek received duplicate function_call_output for the same call_id"
            } else {
                "DeepSeek function_call_output has no preceding function_call with this call_id"
            }));
        }
    }
    if !pending.is_empty() {
        return Err(ProtocolError::invalid_request(
            "DeepSeek function_call is missing its function_call_output",
        ));
    }
    Ok(())
}

fn input_parts(item: &Value) -> &[Value] {
    match item["type"].as_str() {
        Some("function_call_output") => &item["output"],
        Some("message") | None => &item["content"],
        _ => return std::slice::from_ref(item),
    }
    .as_array()
    .map(Vec::as_slice)
    .unwrap_or_default()
}

fn image_facts(url: &str) -> ProtocolResultValue<(usize, u32)> {
    let (mime, encoded) = url
        .strip_prefix("data:")
        .and_then(|data| data.split_once(";base64,"))
        .ok_or_else(|| {
            ProtocolError::invalid_request("DeepSeek requires a materialized image data URL")
        })?;
    if encoded.len() > MAX_IMAGE_BYTES.div_ceil(3) * 4 {
        return Err(ProtocolError::invalid_request(
            "DeepSeek image exceeds 32 MiB",
        ));
    }
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| ProtocolError::invalid_request("DeepSeek image contains invalid base64"))?;
    let mime = mime.split(';').next().unwrap_or_default().trim();
    let facts = crate::media::probe(&bytes)
        .ok()
        .filter(|facts| {
            facts.container.is_image()
                && (mime.eq_ignore_ascii_case(facts.container.mime())
                    || (mime.eq_ignore_ascii_case("image/jpg")
                        && facts.container == crate::media::MediaContainer::Jpeg))
        })
        .ok_or_else(|| {
            ProtocolError::invalid_request(
                "DeepSeek requires JPEG, PNG, GIF or WebP with matching image MIME type",
            )
        })?;
    let (width, height) = (
        facts.width.unwrap_or_default(),
        facts.height.unwrap_or_default(),
    );
    if width == 0 || height == 0 {
        return Err(ProtocolError::invalid_request(
            "DeepSeek requires positive image dimensions",
        ));
    }
    Ok((bytes.len(), width.max(height)))
}

fn add_image_bytes(total: usize, bytes: usize) -> ProtocolResultValue<usize> {
    if bytes > MAX_IMAGE_BYTES {
        return Err(ProtocolError::invalid_request(
            "DeepSeek image exceeds 32 MiB",
        ));
    }
    if total + bytes > MAX_TOTAL_IMAGE_BYTES {
        return Err(ProtocolError::invalid_request(
            "DeepSeek images exceed 64 MiB in total",
        ));
    }
    Ok(total + bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::Method;
    use serde_json::json;

    fn image(mime: &str, bytes: &[u8]) -> Value {
        json!({"type":"input_image", "image_url":format!("data:{mime};base64,{}", STANDARD.encode(bytes))})
    }

    fn gif(width: u16, height: u16) -> Value {
        let mut bytes = b"GIF89a".to_vec();
        bytes.extend(width.to_le_bytes());
        bytes.extend(height.to_le_bytes());
        image("image/gif", &bytes)
    }

    fn request(input: Value) -> HttpRequest {
        let mut request = HttpRequest::new(Method::POST, "https://example.com/responses");
        request.body = HttpBody::Json(json!({"input":input}));
        request
    }

    fn check_image(part: Value) -> ProtocolResultValue<()> {
        validate_request(&mut request(json!([{"role":"user", "content":[part]}])))
    }

    #[test]
    fn matches_out_of_order_screenshots_and_allows_id_reuse_after_the_round() {
        let mut wire = request(json!([
            {"type":"function_call","call_id":"a","name":"left"},
            {"type":"function_call","call_id":"b","name":"right"},
            {"type":"function_call_output","call_id":"b","output":[gif(2, 1)]},
            {"type":"function_call_output","call_id":"a","output":[gif(1, 2)]},
            {"type":"function_call","call_id":"a","name":"next"},
            {"type":"function_call_output","call_id":"a","output":"ok"},
        ]));
        validate_request(&mut wire).unwrap();
    }

    #[test]
    fn rejects_unpaired_and_duplicate_tool_items_before_sending() {
        let call = json!({"type":"function_call","call_id":"a"});
        let other = json!({"type":"function_call","call_id":"b"});
        let output = json!({"type":"function_call_output","call_id":"a","output":"ok"});
        for (input, expected) in [
            (
                json!([{"type":"function_call","call_id":" "}]),
                "requires call_id",
            ),
            (
                json!([call, {"type":"function_call_output"}]),
                "requires call_id",
            ),
            (json!([output, call]), "no preceding"),
            (json!([other, output]), "no preceding"),
            (json!([call, call, output]), "duplicate call_id"),
            (json!([call, other, output, call]), "duplicate call_id"),
            (
                json!([call, output, output]),
                "duplicate function_call_output",
            ),
            (json!([call, other, output]), "missing"),
        ] {
            let error = validate_request(&mut request(input)).unwrap_err();
            assert!(error.message.contains(expected), "{}", error.message);
        }
    }

    #[test]
    fn checks_the_declared_format_against_each_supported_container() {
        for part in [
            image(
                "image/png",
                b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x02",
            ),
            image(
                "image/jpeg",
                b"\xff\xd8\xff\xc0\0\x0b\x08\0\x02\0\x03\x01\x01\x11\0",
            ),
            image(
                "image/webp",
                b"RIFF\x16\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0\x01\0\0\x02\0\0",
            ),
            gif(1, 1),
        ] {
            check_image(part).unwrap();
        }
        for part in [
            image("image/png", b"GIF89a\x01\0\x01\0"),
            image("image/png", b"\x89PNG\r\n\x1a\n"),
            image("image/svg+xml", b"<svg />"),
            gif(0, 10),
            json!({"type":"input_file", "file_data":"data:application/pdf;base64,JVBERg=="}),
            json!({"type":"input_image", "image_url":"http://localhost/private"}),
            json!({"type":"input_image", "image_url":"data:image/png;base64,!!"}),
        ] {
            assert!(check_image(part).is_err());
        }
    }

    #[test]
    fn fifteenth_image_in_tool_output_reduces_the_limit_for_history_too() {
        let mut wire = request(json!([
            {"type":"message","role":"user","content":[gif(8192, 1)]},
            {"type":"function_call","call_id":"a","arguments":{"content":[gif(9999, 1)]}},
            {"type":"function_call_output","call_id":"a","output":vec![gif(1, 4096); 13]},
        ]));
        validate_request(&mut wire).unwrap();
        let HttpBody::Json(body) = &mut wire.body else {
            unreachable!()
        };
        body["input"][2]["output"]
            .as_array_mut()
            .unwrap()
            .push(gif(1, 1));
        assert!(validate_request(&mut wire)
            .unwrap_err()
            .message
            .contains("4096"));
        let HttpBody::Json(body) = &mut wire.body else {
            unreachable!()
        };
        body["input"][0]["content"][0] = gif(4096, 1);
        validate_request(&mut wire).unwrap();
        assert!(check_image(gif(1, 8193)).is_err());
    }

    #[test]
    fn counts_repeated_images_and_decoded_bytes_inclusively() {
        for count in [600, 601] {
            let mut wire = request(json!([{"role":"user","content":vec![gif(1, 1); count]}]));
            assert_eq!(validate_request(&mut wire).is_ok(), count == 600);
        }
        let mib = 1024 * 1024;
        let first = add_image_bytes(0, 32 * mib).unwrap();
        assert!(add_image_bytes(0, 32 * mib + 1).is_err());
        let both = add_image_bytes(first, 32 * mib).unwrap();
        assert!(add_image_bytes(both, 1).is_err());
    }

    #[test]
    fn caps_the_serialized_body_and_preserves_lower_transport_limits() {
        let mut wire = request(json!([{"role":"user","content":[gif(1, 1)]}]));
        wire.max_request_bytes = Some(100 * 1024 * 1024);
        validate_request(&mut wire).unwrap();
        assert_eq!(wire.max_request_bytes, Some(48 * 1024 * 1024));
        wire.max_request_bytes = Some(64);
        validate_request(&mut wire).unwrap();
        assert_eq!(wire.max_request_bytes, Some(64));
        let HttpBody::Json(body) = &wire.body else {
            unreachable!()
        };
        assert!(
            crate::protocol::transport::encode_json(body, wire.max_request_bytes.unwrap()).is_err()
        );
    }
}
