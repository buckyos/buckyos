use crate::canonical::{canonical_json, sha256_hex};
use crate::error::{Code, WsError, WsResult};
use crate::wish::is_input_name;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

pub const MAX_COMMANDS: usize = 64;
pub const MAX_CALLS: u64 = 500;
pub const MAX_PARAMS: usize = 32;
pub const MAX_TEXT_CHARS: usize = 200_000;
pub const DEFAULT_TEXT_CHARS: usize = 20_000;
pub const MAX_LINE_CHARS: usize = 256;
const MAX_INTEGER: i64 = (1 << 53) - 1;
/// `resource`: which of the resource aliases the macro declares for `command` this run uses (one entry, several devices);
/// `os` keeps those bound to a device of that system. It names an alias of the release, never a target.
pub const PARAM_TYPES: &[&str] = &["record", "text", "line", "enum", "integer", "boolean", "id", "time", "resource"];
pub const OSES: &[&str] = &["linux", "macos", "windows"];
const RUN_ID: &str = "run_id";
fn bad(detail: impl Into<String>) -> WsError {
    WsError::invalid_schema(detail)
}

fn unsafe_param(detail: impl Into<String>) -> WsError {
    WsError::sub(Code::InvalidOperation, "PARAM_REFUSED", detail)
}

fn only(o: &Map<String, Value>, keys: &[&str], what: &str) -> WsResult<()> {
    match o.keys().find(|k| !keys.contains(&k.as_str())) {
        Some(k) => Err(bad(format!("{what}: unknown key {k}"))),
        None => Ok(()),
    }
}

fn short(v: Option<&Value>, max: usize) -> bool {
    v.is_none_or(|x| {
        x.as_str()
            .is_some_and(|s| !s.trim().is_empty() && s.chars().count() <= max && !s.chars().any(|c| c.is_control()))
    })
}

fn object<'a>(v: &'a Value, what: &str) -> WsResult<&'a Map<String, Value>> {
    v.as_object().ok_or_else(|| bad(format!("{what} must be an object")))
}

pub fn has_commands(manifest: &Value) -> bool {
    manifest.get("commands").is_some_and(Value::is_array)
}

pub fn type_of(spec: &Value) -> &str {
    spec.as_str().or_else(|| spec.get("type").and_then(Value::as_str)).unwrap_or("")
}

pub fn is_plain_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
        && !s.contains("..")
        && !s.ends_with('.')
}

fn is_time(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 20
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b'T',
            13 | 16 => *c == b':',
            19 => *c == b'Z',
            _ => c.is_ascii_digit(),
        })
}

pub fn enum_values(spec: &Value) -> Vec<&str> {
    spec.get("values").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect()
}

fn check_param_spec(name: &str, spec: &Value, types: &[&str], what: &str) -> WsResult<()> {
    let ty = type_of(spec);
    if !is_input_name(name) || name == RUN_ID {
        return Err(bad(format!("{what}: {name:?} is not a parameter name")));
    }
    if !types.contains(&ty) {
        return Err(bad(format!("{what}.{name}: type is one of {}", types.join(", "))));
    }
    let Some(o) = spec.as_object() else {
        return match ty {
            "enum" | "record" | "resource" => Err(bad(format!("{what}.{name}: {ty} needs an object"))),
            _ => Ok(()),
        };
    };
    only(
        o,
        &["type", "title", "values", "input", "show", "min", "max", "default", "from", "optional", "editable", "command", "os"],
        &format!("{what}.{name}"),
    )?;
    if !short(o.get("title"), 128) {
        return Err(bad(format!("{what}.{name}: title is a short text")));
    }
    for k in ["optional", "editable"] {
        if o.get(k).is_some_and(|v| !v.is_boolean()) {
            return Err(bad(format!("{what}.{name}: {k} is true or false")));
        }
    }
    if matches!(ty, "enum") {
        let values = enum_values(spec);
        let listed = o.get("values").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
        if values.is_empty()
            || values.len() != listed
            || values.len() > 64
            || values
                .iter()
                .any(|v| v.is_empty() || v.len() > 128 || v.starts_with('-') || v.chars().any(char::is_control))
        {
            return Err(bad(format!("{what}.{name}: values lists 1 to 64 short texts that do not start with -")));
        }
    } else if o.contains_key("values") {
        return Err(bad(format!("{what}.{name}: values goes with enum")));
    }
    if ty == "record" {
        if !o.get("input").and_then(Value::as_str).is_some_and(is_input_name) {
            return Err(bad(format!("{what}.{name}: record needs input (a table input)")));
        }
        if o.get("show")
            .is_some_and(|s| !s.as_array().is_some_and(|a| a.len() <= 24 && a.iter().all(|x| short(Some(x), 128))))
        {
            return Err(bad(format!("{what}.{name}: show lists field names")));
        }
    } else if o.contains_key("input") || o.contains_key("show") {
        return Err(bad(format!("{what}.{name}: input and show go with record")));
    }
    if ty == "resource" {
        if o.get("command").and_then(Value::as_str).is_none() || o.get("os").is_some_and(|v| !v.as_str().is_some_and(|s| OSES.contains(&s))) {
            return Err(bad(format!("{what}.{name}: resource names a declared command; os is one of {}", OSES.join(", "))));
        }
    } else if o.contains_key("command") || o.contains_key("os") {
        return Err(bad(format!("{what}.{name}: command and os go with resource")));
    }
    match ty {
        "integer" => {
            if ["min", "max"].iter().any(|k| o.get(*k).is_some_and(|v| v.as_i64().is_none())) {
                return Err(bad(format!("{what}.{name}: min and max are integers")));
            }
        }
        "text" => {
            if o.contains_key("min") || o.get("max").is_some_and(|v| !v.as_u64().is_some_and(|n| n > 0 && n <= MAX_TEXT_CHARS as u64)) {
                return Err(bad(format!("{what}.{name}: max is at most {MAX_TEXT_CHARS} characters")));
            }
        }
        _ if o.contains_key("min") || o.contains_key("max") => return Err(bad(format!("{what}.{name}: min and max go with integer or text"))),
        _ => {}
    }
    if o.contains_key("from")
        && (matches!(ty, "record" | "boolean" | "resource")
            || !o
                .get("from")
                .and_then(Value::as_str)
                .and_then(|f| f.split_once('.'))
                .is_some_and(|(p, f)| is_input_name(p) && !f.trim().is_empty()))
    {
        return Err(bad(format!("{what}.{name}: from is \"record parameter.field\"")));
    }
    if let Some(d) = o.get("default") {
        if ty == "record" {
            return Err(bad(format!("{what}.{name}: record has no default")));
        }
        check_param(name, spec, d).map_err(|e| bad(format!("{what}.{name}: default: {}", e.detail)))?;
    }
    Ok(())
}

pub fn check_param(name: &str, spec: &Value, v: &Value) -> WsResult<Value> {
    let ty = type_of(spec);
    let refuse = |why: &str| unsafe_param(format!("parameter {name}: {why}")).with_data(json!({ "param": name, "type": ty }));
    if ty == "boolean" {
        return v.as_bool().map(Value::from).ok_or_else(|| refuse("true or false"));
    }
    if ty == "integer" {
        let n = v.as_i64().ok_or_else(|| refuse("an integer"))?;
        let (min, max) = (spec["min"].as_i64().unwrap_or(0), spec["max"].as_i64().unwrap_or(MAX_INTEGER));
        return if (min..=max).contains(&n) {
            Ok(json!(n))
        } else {
            Err(refuse(&format!("between {min} and {max}")))
        };
    }
    let s = v.as_str().ok_or_else(|| refuse("a text"))?;
    let ok = match ty {
        "record" => !s.is_empty() && s.len() <= 256,
        "text" => {
            let max = spec["max"].as_u64().map(|n| n as usize).unwrap_or(DEFAULT_TEXT_CHARS);
            if s.chars().count() > max {
                return Err(refuse(&format!("at most {max} characters")));
            }
            !s.contains('\0')
        }
        "line" => !s.is_empty() && s.chars().count() <= MAX_LINE_CHARS && !s.chars().any(char::is_control),
        "enum" => enum_values(spec).contains(&s),
        "id" => is_plain_id(s),
        "resource" => is_input_name(s),
        "time" => is_time(s),
        _ => false,
    };
    if !ok {
        return Err(refuse(match ty {
            "record" => "a record id",
            "line" => "one line of at most 256 characters",
            "enum" => "one of its declared values",
            "id" => "letters, digits, . _ -",
            "resource" => "one of the resources the macro declares",
            "time" => "a UTC time such as 2026-01-31T08:00:00Z",
            _ => "a text",
        }));
    }
    Ok(json!(s))
}

pub fn check_command(command: &Value) -> WsResult<(&str, &str)> {
    let id = command["id"].as_str().unwrap_or_default();
    let part = |s: &str| !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'));
    let Some((module, _)) = id.split_once('.').filter(|(m, op)| part(m) && part(op)) else {
        return Err(bad("a command id names one module and operation"));
    };
    if matches!(module, "external" | "file") && (!matches!(id, "external.run" | "file.copy") || command["version"] != 1) {
        return Err(bad("external.run and file.copy require the published v1 contract"));
    }
    if matches!(module, "executor" | "agent" | "obj" | "aiws" | "rpc") {
        return Err(WsError::sub(Code::PermissionDenied, "COMMAND_DENIED", format!("{id} is not available to macros")));
    }
    let resource = command["resource"]
        .as_str()
        .filter(|s| is_input_name(s))
        .ok_or_else(|| bad("a command needs a resource alias"))?;
    if !command["version"].as_u64().is_some_and(|n| n > 0) || !command["max_calls"].as_u64().is_some_and(|n| (1..=MAX_CALLS).contains(&n)) {
        return Err(bad(format!("{id} needs a positive version and max_calls between 1 and {MAX_CALLS}")));
    }
    Ok((id, resource))
}

pub fn check_commands(manifest: &Map<String, Value>) -> WsResult<()> {
    let commands = manifest
        .get("commands")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("manifest.commands must be an array"))?;
    if commands.len() > MAX_COMMANDS {
        return Err(WsError::limit(format!("at most {MAX_COMMANDS} commands")));
    }
    let mut seen = BTreeSet::new();
    for cmd in commands {
        only(object(cmd, "command")?, &["id", "resource", "version", "max_calls"], "command")?;
        if !seen.insert(check_command(cmd)?) {
            return Err(bad("declare each command and resource pair only once"));
        }
    }
    let empty = Map::new();
    let params = match manifest.get("params") {
        Some(p) => object(p, "manifest.params")?,
        None => &empty,
    };
    if params.len() > MAX_PARAMS {
        return Err(WsError::limit(format!("at most {MAX_PARAMS} parameters")));
    }
    for (name, spec) in params {
        check_param_spec(name, spec, PARAM_TYPES, "manifest.params")?;
        if type_of(spec) == "record"
            && !manifest
                .get("inputs")
                .and_then(|i| i.get(spec["input"].as_str().unwrap_or("")))
                .is_some_and(|i| i["type_id"] == json!(crate::model::TYPE_TABLE))
        {
            return Err(bad(format!("manifest.params.{name}: input names no declared table input")));
        }
        if type_of(spec) == "resource" {
            let aliases: Vec<&Value> = commands.iter().filter(|c| c["id"] == spec["command"]).map(|c| &c["resource"]).collect();
            if aliases.is_empty() || spec.get("default").is_some_and(|d| !aliases.contains(&d)) {
                return Err(bad(format!("manifest.params.{name}: command names a declared command, default one of its resources")));
            }
        }
        if let Some((p, f)) = spec["from"].as_str().and_then(|f| f.split_once('.')) {
            let of = params.get(p).filter(|r| type_of(r) == "record");
            let fields = of.and_then(|r| manifest["inputs"][r["input"].as_str().unwrap_or("")]["fields"].as_array());
            if !fields.is_some_and(|a| a.iter().any(|x| x["name"] == json!(f))) {
                return Err(bad(format!("manifest.params.{name}: from names no declared field of a record parameter")));
            }
        }
    }
    if manifest.get("confirm").is_some_and(|c| !c.is_boolean()) {
        return Err(bad("manifest.confirm is true or false"));
    }
    if manifest.get("exclusive").is_some_and(|e| !e.as_str().is_some_and(|n| params.contains_key(n))) {
        return Err(bad("manifest.exclusive names a parameter"));
    }
    Ok(())
}

/// Whether a call of `id` on `resource` keeps to the resource this run was started with: a macro with a `resource`
/// parameter for the command uses the one chosen, not another it declares.
pub fn chosen_resource(manifest: &Value, params: &Value, id: &str, resource: &str) -> bool {
    let mut chosen = manifest["params"].as_object().into_iter().flatten().filter(|(_, s)| type_of(s) == "resource" && s["command"] == json!(id)).peekable();
    chosen.peek().is_none() || chosen.any(|(name, _)| params[name.as_str()] == json!(resource))
}

pub fn step_digest(kind: &str, alias: &str, action: &str, params: &Value) -> String {
    let v = json!({ "kind": kind, "target": alias, "action": action, "params": params });
    sha256_hex(canonical_json(&v).unwrap_or_default().as_bytes())[..32].to_string()
}

const SECRET_PREFIXES: &[(&str, usize)] = &[
    ("github_pat_", 20),
    ("ghp_", 20),
    ("gho_", 20),
    ("ghu_", 20),
    ("ghs_", 20),
    ("ghr_", 20),
    ("glpat-", 16),
    ("sk-", 20),
    ("xoxb-", 16),
    ("xoxp-", 16),
    ("AKIA", 16),
    ("eyJ", 60),
];
pub const REDACTED: &str = "[redacted]";

fn token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')
}

pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut private_key = false;
    for line in text.split_inclusive('\n') {
        if line.contains("-----BEGIN") && line.contains("PRIVATE KEY") {
            private_key = true;
            out.push_str(REDACTED);
            out.push('\n');
        }
        if private_key {
            private_key = !(line.contains("-----END") && line.contains("PRIVATE KEY"));
            continue;
        }
        redact_line(line, &mut out);
    }
    out
}

fn redact_line(line: &str, out: &mut String) {
    let lower = line.to_ascii_lowercase();
    for marker in ["authorization: bearer ", "authorization: token ", "authorization: basic ", "authorization: "] {
        if let Some(i) = lower.find(marker) {
            out.push_str(&line[..i + marker.len()]);
            out.push_str(REDACTED);
            if line.ends_with('\n') {
                out.push('\n');
            }
            return;
        }
    }
    let mut i = 0;
    let mut prev = None;
    while i < line.len() {
        let rest = &line[i..];
        if prev.is_none_or(|c: char| !c.is_ascii_alphanumeric()) {
            if let Some((_, _)) = SECRET_PREFIXES
                .iter()
                .find(|(p, min)| rest.starts_with(p) && rest[p.len()..].chars().take_while(|c| token_char(*c)).count() >= *min)
            {
                let len: usize = rest.chars().take_while(|c| token_char(*c)).map(char::len_utf8).sum();
                out.push_str(REDACTED);
                i += len;
                prev = Some('x');
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix("://") {
            let end = after.find(|c: char| c.is_whitespace() || matches!(c, '/' | '"' | '\'' | '<' | '>')).unwrap_or(after.len());
            if let Some(at) = after[..end].rfind('@') {
                out.push_str("://");
                out.push_str(REDACTED);
                i += 3 + at;
                prev = Some('x');
                continue;
            }
        }
        let c = rest.chars().next().unwrap_or('\0');
        out.push(c);
        i += c.len_utf8();
        prev = Some(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contracts_are_closed() {
        let cmd = json!({"id":"system.info","version":1,"resource":"zone","max_calls":1});
        let check = |c: Value| crate::wish::check_manifest(&json!({"inputs":{},"results":{},"commands":c}));
        assert!(check(json!([cmd])).is_ok());
        assert!(check(json!([])).is_ok());
        assert!(check(json!([cmd, cmd])).is_err());
        for id in [
            "executor.exec",
            "external.shell",
            "file.read",
            "agent.runtime",
            "obj.call",
            "aiws.macro",
            "rpc.call",
            "bucket.*",
            "BUCKET.ls",
            "module.sub.op",
        ] {
            let mut forged = cmd.clone();
            forged["id"] = json!(id);
            assert!(check(json!([forged])).is_err(), "{id}");
        }
        for property in ["argv", "endpoint", "token", "binding", "profile"] {
            let mut forged = cmd.clone();
            forged[property] = json!("anything");
            assert!(check(json!([forged])).is_err());
        }
        assert!(crate::wish::check_manifest(&json!({"inputs":{},"results":{},"targets":{}})).is_err());
        assert!(crate::wish::check_manifest(&json!({"inputs":{},"results":{},"zone":[],"commands":[]})).is_err());
    }

    #[test]
    fn command_parameters_are_data() {
        let ok = |t: &str, v: &str| check_param("x", &json!(t), &json!(v)).is_ok();
        assert_eq!(check_param("x", &json!("integer"), &json!(20_123_456_789_i64)).unwrap(), json!(20_123_456_789_i64));
        assert!(check_param("x", &json!("integer"), &json!(1_i64 << 53)).is_err());
        assert!(check_param("x", &json!({"type":"integer","max":9}), &json!(10)).is_err());
        assert!(ok("time", "2026-01-31T08:00:00Z") && !ok("time", "2026-01-31"));
        assert!(ok("id", "todo-1.a") && !ok("id", "../x") && !ok("id", "-x") && !ok("id", "a/b"));
        assert!(ok("line", "text; $(echo test)") && !ok("line", "a\nb"));
        let valid = |params: Value| {
            let value = json!({"commands":[],"params":params,"inputs":{"plan":{"type_id":crate::model::TYPE_TABLE,"fields":[{"name":"title"}]}}});
            check_commands(value.as_object().unwrap()).is_ok()
        };
        assert!(valid(
            json!({"todo":{"type":"record","input":"plan"},"label":{"type":"text","from":"todo.title","editable":true}})
        ));
        assert!(!valid(json!({"todo":{"type":"record","input":"other"}})));
        assert!(!valid(json!({"todo":{"type":"record","input":"plan"},"label":{"type":"text","from":"todo.hidden"}})));
        assert!(!valid(json!({"run_id":"id"})));
    }

    #[test]
    fn a_resource_parameter_picks_one_declared_alias() {
        let call = |id: &str, r: &str| json!({"id":id,"version":1,"resource":r,"max_calls":1});
        let manifest = |spec: Value| json!({"inputs":{},"commands":[call("external.run","linux"),call("external.run","windows"),call("system.info","zone")],"params":{"runtime":spec}});
        let check = |spec: Value| check_commands(manifest(spec).as_object().unwrap());
        let good = json!({"type":"resource","command":"external.run","title":"Runtime","os":"windows","default":"windows"});
        assert!(check(good.clone()).is_ok());
        for bad in [json!("resource"), json!({"type":"resource"}), json!({"type":"resource","command":"file.copy"}), json!({"type":"resource","command":"external.run","default":"zone"}),
                    json!({"type":"resource","command":"external.run","os":"beos"}), json!({"type":"line","command":"external.run"})] {
            assert!(check(bad.clone()).is_err(), "{bad}");
        }
        let (m, params) = (manifest(good), json!({"runtime":"windows"}));
        assert!(chosen_resource(&m, &params, "external.run", "windows") && !chosen_resource(&m, &params, "external.run", "linux"));
        assert!(chosen_resource(&m, &params, "system.info", "zone") && !chosen_resource(&m, &json!({}), "external.run", "linux"));
    }

    #[test]
    fn secrets_are_removed() {
        let t = format!(
            "token ghp_{} done\nAuthorization: Bearer abc.def\nhttps://user:pw@github.com/a/b and sk-short\n",
            "a".repeat(36)
        );
        assert_eq!(
            redact(&t),
            "token [redacted] done\nAuthorization: Bearer [redacted]\nhttps://[redacted]@github.com/a/b and sk-short\n"
        );
        assert_eq!(
            redact("a\n-----BEGIN OPENSSH PRIVATE KEY-----\nxx\n-----END OPENSSH PRIVATE KEY-----\nb"),
            "a\n[redacted]\nb"
        );
        // i18n-exempt: sample log input checks that redaction preserves ordinary CJK text.
        assert_eq!(redact("ok 正常 mail a@b.c"), "ok 正常 mail a@b.c");
    }
}
