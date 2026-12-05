//! Request bodies other than a JSON object: `multipart/form-data` (file
//! uploads of the OpenAI images, audio and videos endpoints), query strings
//! and percent-encoded path segments. Written here instead of taking a
//! dependency; only what the protocol servers read is supported.

use serde_json::{Map, Value};

use super::ServerError;

/// One uploaded file of a multipart body.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FormFile {
    pub filename: Option<String>,
    pub content_type: Option<String>,
    pub data: Vec<u8>,
}

/// A request body as the decoders read it: the text fields as a JSON object
/// (a JSON body as it is; a multipart body's text fields as strings, a
/// repeated field or one named `x[]` as an array under `x`, `x[y]` as an
/// object under `x`, the way the OpenAI SDKs send nested values) and the files
/// of a multipart body under their field name (without `[]`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RequestBody {
    pub fields: Map<String, Value>,
    pub files: Vec<(String, FormFile)>,
    pub multipart: bool,
}

impl RequestBody {
    pub(crate) fn files(&self, name: &str) -> Vec<&FormFile> {
        self.files
            .iter()
            .filter(|(field, _)| field == name)
            .map(|(_, file)| file)
            .collect()
    }

    /// Every field and file name, for the unknown-parameter check.
    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.fields
            .keys()
            .map(String::as_str)
            .chain(self.files.iter().map(|(name, _)| name.as_str()))
    }
}

fn media_type(content_type: Option<&str>) -> String {
    content_type
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

/// Reads a JSON object or (when `multipart` is allowed) a
/// `multipart/form-data` body, by its `Content-Type`.
pub(crate) fn read_body(
    content_type: Option<&str>,
    body: &[u8],
    multipart: bool,
    json: bool,
) -> Result<RequestBody, ServerError> {
    let media = media_type(content_type);
    if media == "multipart/form-data" {
        if !multipart {
            return Err(ServerError::invalid_body(
                "This endpoint takes a JSON body, not multipart/form-data.",
            ));
        }
        return parse_multipart(content_type.unwrap_or(""), body);
    }
    if !json {
        return Err(ServerError::invalid_body(
            "This endpoint takes a multipart/form-data body.",
        ));
    }
    let fields = super::openai::parse_object(body)?;
    Ok(RequestBody {
        fields,
        files: Vec::new(),
        multipart: false,
    })
}

fn boundary(content_type: &str) -> Option<String> {
    content_type.split(';').skip(1).find_map(|parameter| {
        let (name, value) = parameter.split_once('=')?;
        name.trim()
            .eq_ignore_ascii_case("boundary")
            .then(|| value.trim().trim_matches('"').to_string())
            .filter(|value| !value.is_empty() && value.len() <= 70)
    })
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from > haystack.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|position| position + from)
}

/// `name="value"` parameters of a `Content-Disposition` header.
fn disposition_parameter(header: &str, wanted: &str) -> Option<String> {
    let mut rest = header.split_once(';')?.1;
    loop {
        let trimmed = rest.trim_start();
        let (name, after) = trimmed.split_once('=')?;
        let name = name.trim();
        let (value, next) = if let Some(quoted) = after.strip_prefix('"') {
            let mut value = String::new();
            let mut chars = quoted.char_indices();
            let mut end = None;
            while let Some((position, ch)) = chars.next() {
                match ch {
                    '\\' => {
                        if let Some((_, escaped)) = chars.next() {
                            value.push(escaped);
                        }
                    }
                    '"' => {
                        end = Some(position + 1);
                        break;
                    }
                    other => value.push(other),
                }
            }
            let end = end?;
            (value, &quoted[end..])
        } else {
            let end = after.find(';').unwrap_or(after.len());
            (after[..end].trim().to_string(), &after[end..])
        };
        if name.eq_ignore_ascii_case(wanted) {
            return Some(value);
        }
        rest = next.trim_start().strip_prefix(';')?;
    }
}

/// Puts a text field into `fields` the way the OpenAI SDKs flatten a form
/// (`qs` with brackets): `a[b][c]` is `{"a": {"b": {"c": …}}}`, `a[]` and a
/// repeated `a` append to an array.
fn insert_text(fields: &mut Map<String, Value>, name: &str, value: String) -> Result<(), ServerError> {
    let (head, path) = split_name(name).ok_or_else(|| {
        ServerError::invalid_body(format!("Invalid multipart body: the field name `{name}` is malformed."))
    })?;
    insert_at(fields, head, &path, Value::String(value), name)
}

/// `a[b][]` → `("a", ["b", ""])`; `None` for a malformed name or a `[]`
/// that is not last.
fn split_name(name: &str) -> Option<(&str, Vec<&str>)> {
    let (head, mut rest) = match name.find('[') {
        Some(index) => (&name[..index], &name[index..]),
        None => (name, ""),
    };
    if head.is_empty() {
        return None;
    }
    let mut path = Vec::new();
    while !rest.is_empty() {
        let inner = rest.strip_prefix('[')?;
        let end = inner.find(']')?;
        path.push(&inner[..end]);
        rest = &inner[end + 1..];
    }
    if path.iter().rev().skip(1).any(|segment| segment.is_empty()) {
        return None;
    }
    Some((head, path))
}

fn insert_at(
    map: &mut Map<String, Value>,
    key: &str,
    path: &[&str],
    value: Value,
    name: &str,
) -> Result<(), ServerError> {
    let conflict = || {
        ServerError::invalid_body(format!(
            "Invalid multipart body: the field `{name}` conflicts with another field."
        ))
    };
    match path.split_first() {
        None => match map.get_mut(key) {
            Some(Value::Array(items)) => items.push(value),
            Some(Value::Object(_)) => return Err(conflict()),
            Some(existing) => {
                let first = existing.take();
                *existing = Value::Array(vec![first, value]);
            }
            None => {
                map.insert(key.to_string(), value);
            }
        },
        // `key[]`: `split_name` keeps it last.
        Some((&"", _)) => match map
            .entry(key.to_string())
            .or_insert_with(|| Value::Array(Vec::new()))
        {
            Value::Array(items) => items.push(value),
            Value::Object(_) => return Err(conflict()),
            existing => {
                let first = existing.take();
                *existing = Value::Array(vec![first, value]);
            }
        },
        Some((child, rest)) => {
            let Value::Object(inner) = map
                .entry(key.to_string())
                .or_insert_with(|| Value::Object(Map::new()))
            else {
                return Err(conflict());
            };
            insert_at(inner, child, rest, value, name)?;
        }
    }
    Ok(())
}

pub(crate) fn parse_multipart(content_type: &str, body: &[u8]) -> Result<RequestBody, ServerError> {
    let invalid =
        |message: &str| ServerError::invalid_body(format!("Invalid multipart body: {message}"));
    let boundary = boundary(content_type).ok_or_else(|| invalid("the boundary is missing"))?;
    let delimiter = format!("--{boundary}").into_bytes();
    let mut position = find(body, &delimiter, 0).ok_or_else(|| invalid("no part starts"))?;
    let mut parsed = RequestBody {
        multipart: true,
        ..RequestBody::default()
    };
    loop {
        position += delimiter.len();
        if body[position..].starts_with(b"--") {
            return Ok(parsed);
        }
        if !body[position..].starts_with(b"\r\n") {
            return Err(invalid("a boundary is not followed by a line break"));
        }
        position += 2;
        let headers_end =
            find(body, b"\r\n\r\n", position).ok_or_else(|| invalid("part headers do not end"))?;
        let headers = std::str::from_utf8(&body[position..headers_end])
            .map_err(|_| invalid("part headers are not text"))?;
        let data_start = headers_end + 4;
        let mut closing = b"\r\n".to_vec();
        closing.extend_from_slice(&delimiter);
        let data_end =
            find(body, &closing, data_start).ok_or_else(|| invalid("a part does not end"))?;
        let mut name = None;
        let mut filename = None;
        let mut part_type = None;
        for line in headers.split("\r\n") {
            let Some((header, value)) = line.split_once(':') else {
                return Err(invalid("a part header has no value"));
            };
            let header = header.trim();
            if header.eq_ignore_ascii_case("content-disposition") {
                if !value
                    .trim_start()
                    .to_ascii_lowercase()
                    .starts_with("form-data")
                {
                    return Err(invalid("a part is not form-data"));
                }
                name = disposition_parameter(value, "name");
                filename = disposition_parameter(value, "filename");
            } else if header.eq_ignore_ascii_case("content-type") {
                part_type = Some(value.trim().to_string());
            }
        }
        let name = name
            .filter(|name| !name.is_empty())
            .ok_or_else(|| invalid("a part has no field name"))?;
        let data = body[data_start..data_end].to_vec();
        if filename.is_some() {
            let key = name.strip_suffix("[]").unwrap_or(&name).to_string();
            parsed.files.push((
                key,
                FormFile {
                    filename: filename.filter(|filename| !filename.is_empty()),
                    content_type: part_type,
                    data,
                },
            ));
        } else {
            let text = String::from_utf8(data)
                .map_err(|_| ServerError::invalid_type(&name, "UTF-8 text"))?;
            insert_text(&mut parsed.fields, &name, text)?;
        }
        position = data_end + 2;
    }
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// `%XX` decoding; `plus_is_space` for query strings.
pub(crate) fn percent_decode(value: &str, plus_is_space: bool) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut position = 0;
    while position < bytes.len() {
        match bytes[position] {
            b'%' => {
                let high = hex_value(*bytes.get(position + 1)?)?;
                let low = hex_value(*bytes.get(position + 2)?)?;
                decoded.push(high * 16 + low);
                position += 3;
            }
            b'+' if plus_is_space => {
                decoded.push(b' ');
                position += 1;
            }
            byte => {
                decoded.push(byte);
                position += 1;
            }
        }
    }
    String::from_utf8(decoded).ok()
}

/// The query string as name → value; a name given twice is refused.
pub(crate) fn parse_query(query: Option<&str>) -> Result<Map<String, Value>, ServerError> {
    let mut parameters = Map::new();
    for pair in query
        .unwrap_or("")
        .split('&')
        .filter(|pair| !pair.is_empty())
    {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let name = percent_decode(name, true)
            .ok_or_else(|| ServerError::invalid_value("query", "the query string is not valid."))?;
        let value = percent_decode(value, true)
            .ok_or_else(|| ServerError::invalid_value(&name, "the value is not valid."))?;
        if parameters
            .insert(name.clone(), Value::String(value))
            .is_some()
        {
            return Err(ServerError::invalid_value(
                &name,
                "is given more than once.",
            ));
        }
    }
    Ok(parameters)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn multipart(parts: &[(&str, Option<&str>, &[u8])]) -> (String, Vec<u8>) {
        let boundary = "XyZ123";
        let mut body = Vec::new();
        for (name, filename, data) in parts {
            body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            match filename {
                Some(filename) => body.extend_from_slice(
                    format!(
                        "Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\nContent-Type: image/png\r\n\r\n"
                    )
                    .as_bytes(),
                ),
                None => body.extend_from_slice(
                    format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
                ),
            }
            body.extend_from_slice(data);
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        (format!("multipart/form-data; boundary={boundary}"), body)
    }

    #[test]
    fn multipart_fields_and_files_are_read_by_name() {
        let (content_type, body) = multipart(&[
            ("model", None, b"gpt-image-1@openai-main"),
            ("prompt", None, b"a fox\r\nin snow"),
            ("image[]", Some("a.png"), b"\x89PNG\r\n--XyZ12"),
            ("image[]", Some("b.png"), b"second"),
            ("timestamp_granularities[]", None, b"segment"),
            ("tag", None, b"one"),
            ("tag", None, b"two"),
        ]);
        let parsed = read_body(Some(&content_type), &body, true, false).unwrap();
        assert!(parsed.multipart);
        assert_eq!(parsed.fields["model"], "gpt-image-1@openai-main");
        assert_eq!(parsed.fields["prompt"], "a fox\r\nin snow");
        assert_eq!(parsed.fields["timestamp_granularities"], json!(["segment"]));
        assert_eq!(parsed.fields["tag"], json!(["one", "two"]));
        let images = parsed.files("image");
        assert_eq!(images.len(), 2);
        assert_eq!(images[0].data, b"\x89PNG\r\n--XyZ12");
        assert_eq!(images[0].filename.as_deref(), Some("a.png"));
        assert_eq!(images[0].content_type.as_deref(), Some("image/png"));
        assert_eq!(images[1].data, b"second");
    }

    #[test]
    fn bracketed_names_nest_the_way_the_openai_sdks_flatten_them() {
        let (content_type, body) = multipart(&[
            ("video[id]", None, b"task-1"),
            ("input_reference[image_url]", None, b"https://x/a.png"),
            ("chunking_strategy[type]", None, b"server_vad"),
            ("chunking_strategy[threshold]", None, b"0.5"),
            ("a[b][c]", None, b"deep"),
            ("a[b][list][]", None, b"1"),
            ("a[b][list][]", None, b"2"),
        ]);
        let parsed = read_body(Some(&content_type), &body, true, false).unwrap();
        assert_eq!(parsed.fields["video"], json!({"id": "task-1"}));
        assert_eq!(parsed.fields["input_reference"], json!({"image_url": "https://x/a.png"}));
        assert_eq!(
            parsed.fields["chunking_strategy"],
            json!({"type": "server_vad", "threshold": "0.5"})
        );
        assert_eq!(parsed.fields["a"], json!({"b": {"c": "deep", "list": ["1", "2"]}}));

        for parts in [
            vec![("video[id", None, &b"x"[..])],
            vec![("[id]", None, &b"x"[..])],
            vec![("a[][b]", None, &b"x"[..])],
            vec![("video", None, &b"x"[..]), ("video[id]", None, &b"y"[..])],
            vec![("video[id]", None, &b"y"[..]), ("video", None, &b"x"[..])],
            vec![("video[id]", None, &b"y"[..]), ("video[]", None, &b"x"[..])],
        ] {
            let (content_type, body) = multipart(&parts);
            let error = read_body(Some(&content_type), &body, true, false).unwrap_err();
            assert_eq!(error.status, http::StatusCode::BAD_REQUEST, "{parts:?}");
        }
    }

    #[test]
    fn malformed_bodies_are_refused() {
        assert!(read_body(Some("multipart/form-data"), b"--x\r\n", true, false).is_err());
        assert!(read_body(
            Some("multipart/form-data; boundary=x"),
            b"--x\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nno end",
            true,
            false
        )
        .is_err());
        assert!(read_body(Some("application/json"), b"{}", true, false).is_err());
        assert!(read_body(
            Some("multipart/form-data; boundary=x"),
            b"--x--",
            false,
            true
        )
        .is_err());
        assert!(read_body(None, b"[1]", false, true).is_err());
        assert_eq!(
            read_body(Some("application/json"), br#"{"a":1}"#, true, true)
                .unwrap()
                .fields["a"],
            1
        );
    }

    #[test]
    fn queries_and_paths_are_percent_decoded() {
        assert_eq!(
            percent_decode("gpt-5.1%3Areasoning-high%40openai-main", false).as_deref(),
            Some("gpt-5.1:reasoning-high@openai-main")
        );
        assert_eq!(percent_decode("a+b", false).as_deref(), Some("a+b"));
        assert_eq!(percent_decode("%zz", false), None);
        let query = parse_query(Some("limit=5&after_id=a%40b&beta=true")).unwrap();
        assert_eq!(query["limit"], "5");
        assert_eq!(query["after_id"], "a@b");
        assert!(parse_query(Some("a=1&a=2")).is_err());
        assert!(parse_query(None).unwrap().is_empty());
    }
}
