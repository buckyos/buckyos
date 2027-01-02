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
pub const MAX_COMMAND_LINE_CHARS: usize = 1024;
/// `runtime`: one of the machines of the Agent that runs the macro; `os` keeps those of that system.
pub const PARAM_TYPES: &[&str] = &["record", "text", "line", "enum", "integer", "boolean", "id", "time", "runtime"];
pub const FILE_COPY: &str = "file.copy";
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
            "enum" | "record" => Err(bad(format!("{what}.{name}: {ty} needs an object"))),
            _ => Ok(()),
        };
    };
    only(
        o,
        &["type", "title", "values", "input", "show", "min", "max", "default", "from", "optional", "editable", "os"],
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
    if o.get("os").is_some_and(|v| ty != "runtime" || !v.as_str().is_some_and(|s| OSES.contains(&s))) {
        return Err(bad(format!("{what}.{name}: os goes with runtime and is one of {}", OSES.join(", "))));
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
        && (matches!(ty, "record" | "boolean")
            || !o
                .get("from")
                .and_then(Value::as_str)
                .and_then(|f| f.split_once('.'))
                .is_some_and(|(p, f)| is_input_name(p) && !f.trim().is_empty()))
    {
        return Err(bad(format!("{what}.{name}: from is \"record parameter.field\"")));
    }
    if let Some(d) = o.get("default") {
        if matches!(ty, "record" | "runtime") {
            return Err(bad(format!("{what}.{name}: {ty} has no default")));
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
        "runtime" => !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control),
        "time" => is_time(s),
        _ => false,
    };
    if !ok {
        return Err(refuse(match ty {
            "record" => "a record id",
            "line" => "one line of at most 256 characters",
            "enum" => "one of its declared values",
            "id" => "letters, digits, . _ -",
            "runtime" => "the ID of a machine of the Agent",
            "time" => "a UTC time such as 2026-01-31T08:00:00Z",
            _ => "a text",
        }));
    }
    Ok(json!(s))
}

/// A BuckyOS command is `module.operation`; the name of a custom command has no dot.
pub fn is_custom(name: &str) -> bool {
    !name.contains('.')
}

fn check_name(name: &str) -> WsResult<()> {
    let part = |s: &str| s.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric()) && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    match name.split('.').collect::<Vec<_>>()[..] {
        [custom] if part(custom) => Ok(()),
        [module, operation] if part(module) && part(operation) => Ok(()),
        _ => Err(bad(format!("{name:?} is not a command name: letters, digits, _ and -, with one dot only in a BuckyOS command"))),
    }
}

pub fn command_names(manifest: &Value) -> impl Iterator<Item = &str> {
    manifest["commands"].as_array().into_iter().flatten().filter_map(Value::as_str)
}

/// The security level of a background macro: 3 when it starts programs on a machine, else 2.
pub fn level(manifest: &Value) -> u64 {
    if command_names(manifest).any(is_custom) {
        3
    } else {
        2
    }
}

pub fn needs_machine(manifest: &Value) -> bool {
    command_names(manifest).any(|c| is_custom(c) || c == FILE_COPY)
}

/// The words of a command line: split at spaces, `"…"` and `'…'` keep theirs. A backslash is a character like any other.
pub fn split_line(line: &str) -> WsResult<Vec<String>> {
    if line.chars().count() > MAX_COMMAND_LINE_CHARS || line.chars().any(char::is_control) {
        return Err(bad(format!("a command line is one line of at most {MAX_COMMAND_LINE_CHARS} characters")));
    }
    let (mut words, mut word, mut quote) = (Vec::new(), None::<String>, None);
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            None if matches!(c, '"' | '\'') => {
                quote = Some(c);
                word.get_or_insert_with(String::new);
            }
            None if c.is_whitespace() => words.extend(word.take()),
            _ => word.get_or_insert_with(String::new).push(c),
        }
    }
    words.extend(word);
    if quote.is_some() || words.first().is_none_or(String::is_empty) {
        return Err(bad("a command line starts with a program and closes its quotes"));
    }
    Ok(words)
}

/// The custom commands of a workspace or a template, `[{ name, line }]`: an empty line is the name itself.
pub fn check_table(commands: &Value) -> WsResult<Vec<Value>> {
    let list = commands
        .as_array()
        .filter(|l| l.len() <= MAX_COMMANDS)
        .ok_or_else(|| bad(format!("commands is a list of at most {MAX_COMMANDS} commands")))?;
    let mut seen = BTreeSet::new();
    list.iter()
        .map(|c| {
            only(object(c, "command")?, &["name", "line"], "command")?;
            let name = c["name"].as_str().unwrap_or("").trim();
            check_name(name)?;
            if !is_custom(name) {
                return Err(bad(format!("{name}: a custom command has no dot in its name")));
            }
            if !seen.insert(name.to_string()) {
                return Err(bad(format!("{name} is listed twice")));
            }
            let line = c["line"].as_str().map(str::trim).filter(|l| !l.is_empty()).unwrap_or(name);
            split_line(line)?;
            Ok(json!({ "name": name, "line": line }))
        })
        .collect()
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
        let name = cmd.as_str().ok_or_else(|| bad("commands lists command names"))?;
        check_name(name)?;
        if !seen.insert(name) {
            return Err(bad(format!("{name} is declared twice")));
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

pub fn step_digest(target: &str, name: &str, request: &Value) -> String {
    let v = json!({ "target": target, "action": name, "params": request });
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

/// The text without the credentials in it. In JSON (one value or several, the way a command prints them) every string is
/// cleaned by itself: a rule that takes the rest of a line would take the rest of the document, which is often one line.
pub fn redact(text: &str) -> String {
    redact_json(text).unwrap_or_else(|| redact_text(text))
}

/// Only the strings that had a credential change; the answer is JSON again. `None`: the text is not JSON.
fn redact_json(text: &str) -> Option<String> {
    let mut values = serde_json::Deserializer::from_str(text).into_iter::<serde::de::IgnoredAny>();
    if !text.contains('"') || values.any(|v| v.is_err()) {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('"') {
        let mut escaped = false;
        let closing = rest[start + 1..].find(|c: char| {
            let closes = c == '"' && !escaped;
            escaped = c == '\\' && !escaped;
            closes
        })?;
        let end = start + closing + 2;
        let literal = &rest[start..end];
        let value: String = serde_json::from_str(literal).ok()?;
        let clean = redact(&value);
        out.push_str(&rest[..start]);
        if clean == value {
            out.push_str(literal);
        } else {
            out.push_str(&serde_json::to_string(&clean).ok()?);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    Some(out)
}

fn redact_text(text: &str) -> String {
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
    fn commands_are_names() {
        let check = |c: Value| crate::wish::check_manifest(&json!({"inputs":{},"results":{},"commands":c}));
        assert!(check(json!(["system.info", "file.copy", "gh", "aiws-workspace"])).is_ok());
        assert!(check(json!([])).is_ok());
        assert!(check(json!(["gh", "gh"])).is_err());
        for name in ["", "bucket.*", "module.sub.op", ".ls", "-x", "a b", "a/b", "gh;ls"] {
            assert!(check(json!([name])).is_err(), "{name}");
        }
        assert!(check(json!([{"id":"system.info","version":1,"resource":"zone","max_calls":1}])).is_err());
        assert!(crate::wish::check_manifest(&json!({"inputs":{},"results":{},"targets":{}})).is_err());
        assert!(crate::wish::check_manifest(&json!({"inputs":{},"results":{},"zone":[],"commands":[]})).is_err());
    }

    #[test]
    fn the_level_follows_from_the_commands() {
        let of = |c: Value| {
            let m = json!({ "commands": c });
            (level(&m), needs_machine(&m))
        };
        assert_eq!(of(json!([])), (2, false));
        assert_eq!(of(json!(["bucket.ls"])), (2, false));
        assert_eq!(of(json!(["bucket.ls", "file.copy"])), (2, true));
        assert_eq!(of(json!(["bucket.ls", "gh"])), (3, true));
    }

    #[test]
    fn a_command_line_is_words_and_no_shell() {
        let words = |l: &str| split_line(l).unwrap();
        assert_eq!(words("cmd /c codex"), ["cmd", "/c", "codex"]);
        assert_eq!(words(r#""C:\Program Files\GitHub CLI\gh.exe"  --x='a b' """#), [r"C:\Program Files\GitHub CLI\gh.exe", "--x=a b", ""]);
        assert_eq!(words("sh -c 'echo $HOME; ls | wc'"), ["sh", "-c", "echo $HOME; ls | wc"]);
        for bad in ["", "  ", "'' x", "gh \"x", "a\nb"] {
            assert!(split_line(bad).is_err(), "{bad:?}");
        }
        assert_eq!(check_table(&json!([{"name":"gh","line":" "},{"name":"workspace","line":"aiws-workspace"}])).unwrap(), [json!({"name":"gh","line":"gh"}), json!({"name":"workspace","line":"aiws-workspace"})]);
        for bad in [json!([{"name":"bucket.ls","line":"x"}]), json!([{"name":"a"},{"name":"a"}]), json!([{"name":"a","cwd":"/"}]), json!({}), json!([{"name":"a","line":"'"}])] {
            assert!(check_table(&bad).is_err(), "{bad}");
        }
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
    fn a_runtime_parameter_names_a_machine() {
        let check = |spec: Value| {
            let m = json!({"commands":["gh"],"inputs":{"tasks":{"type_id":crate::model::TYPE_TABLE,"fields":[{"name":"machine"}]}},"params":{"task":{"type":"record","input":"tasks"},"machine":spec}});
            check_commands(m.as_object().unwrap())
        };
        for good in [json!("runtime"), json!({"type":"runtime","os":"windows"}), json!({"type":"runtime","from":"task.machine","optional":true})] {
            assert!(check(good.clone()).is_ok(), "{good}");
        }
        for bad in [json!({"type":"runtime","os":"beos"}), json!({"type":"runtime","default":"dev"}), json!({"type":"line","os":"linux"}), json!({"type":"runtime","command":"gh"})] {
            assert!(check(bad.clone()).is_err(), "{bad}");
        }
        assert!(check_param("m", &json!("runtime"), &json!("dev box")).is_ok());
        assert!(check_param("m", &json!("runtime"), &json!("")).is_err());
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

    #[test]
    fn json_without_its_secrets_is_still_json() {
        let token = format!("ghp_{}", "a".repeat(36));
        let key = "-----BEGIN PRIVATE KEY-----\nxx\n-----END PRIVATE KEY-----";
        let issues = json!({ "nodes": [
            { "body": "call it with `Authorization: Bearer abc.def`\nthen \"go\"", "number": 1 },
            { "body": format!("log:\n{token}\nend"), "number": 2 },
            { "body": format!("a\n{key}\nb"), "number": 3 },
            { "body": json!({ "header": "Authorization: Basic eHg=", "next": 1 }).to_string(), "number": 4 },
        ], "more": false });
        let clean = json!({ "nodes": [
            { "body": "call it with `Authorization: Bearer [redacted]\nthen \"go\"", "number": 1 },
            { "body": "log:\n[redacted]\nend", "number": 2 },
            { "body": "a\n[redacted]\nb", "number": 3 },
            { "body": json!({ "header": "Authorization: Basic [redacted]", "next": 1 }).to_string(), "number": 4 },
        ], "more": false });
        let read = |t: &str| serde_json::from_str::<Value>(&redact(t)).unwrap();
        assert_eq!(read(&format!("{issues}\n")), clean);
        assert_eq!(read(&serde_json::to_string_pretty(&issues).unwrap()), clean);
        assert_eq!(redact(&format!("{{\"a\":\"{token}\"}}\n{{\"n\": 1.50, \"b\":\"\\u4e00\\\\\"}}\n")), "{\"a\":\"[redacted]\"}\n{\"n\": 1.50, \"b\":\"\\u4e00\\\\\"}\n");
        assert_eq!(redact(r#"{"a": "Authorization: Bearer abc"#), r#"{"a": "Authorization: Bearer [redacted]"#);
    }
}
