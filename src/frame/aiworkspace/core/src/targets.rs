use crate::canonical::{canonical_json, sha256_hex};
use crate::error::{Code, WsError, WsResult};
use crate::wish::is_input_name;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_TARGETS: usize = 8;
pub const MAX_ACTIONS: usize = 64;
pub const MAX_ARGV: usize = 64;
pub const MAX_ARG_CHARS: usize = 8000;
pub const MAX_FILES: usize = 32;
pub const MAX_PARAMS: usize = 32;
pub const MAX_CANDIDATES: usize = 32;
pub const MAX_ACTION_SECS: u64 = 3600;
pub const DEFAULT_ACTION_SECS: u64 = 120;
pub const MAX_ACTION_CALLS: u64 = 500;
pub const MAX_TEXT_CHARS: usize = 200_000;
pub const DEFAULT_TEXT_CHARS: usize = 20_000;
pub const MAX_LINE_CHARS: usize = 256;
pub const MAX_COMMAND_BYTES: usize = 64 * 1024;
pub const OSES: &[&str] = &["linux", "macos", "windows"];
const MAX_INTEGER: i64 = (1 << 53) - 1;
pub const PARAM_TYPES: &[&str] = &["record", "command", "system", "text", "line", "enum", "integer", "boolean", "id", "git_commit", "git_ref", "github_repo", "time"];
const ACTION_PARAM_TYPES: &[&str] = &["text", "line", "enum", "integer", "id", "git_commit", "git_ref", "github_repo", "time"];
const RUN_ID: &str = "run_id";
const FILE_REF: &str = "file:";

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
    v.is_none_or(|x| x.as_str().is_some_and(|s| !s.trim().is_empty() && s.chars().count() <= max && !s.chars().any(|c| c.is_control())))
}

fn object<'a>(v: &'a Value, what: &str) -> WsResult<&'a Map<String, Value>> {
    v.as_object().ok_or_else(|| bad(format!("{what} must be an object")))
}

pub fn has_targets(manifest: &Value) -> bool {
    manifest.get("targets").is_some_and(Value::is_object)
}

pub fn type_of(spec: &Value) -> &str {
    spec.as_str().or_else(|| spec.get("type").and_then(Value::as_str)).unwrap_or("")
}

pub fn is_git_commit(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_hexdigit())
}

pub fn is_git_ref(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'/' | b'+' | b'-'))
        && !s.starts_with(['-', '/', '.', '+'])
        && !s.ends_with(['/', '.'])
        && !s.contains("..")
        && !s.contains("//")
        && !s.contains("/.")
        && !s.split('/').any(|p| p.ends_with(".lock"))
}

pub fn is_github_repo(s: &str) -> bool {
    let Some((owner, repo)) = s.split_once('/') else { return false };
    let owner_ok = !owner.is_empty() && owner.len() <= 39 && owner.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') && !owner.starts_with('-') && !owner.ends_with('-');
    let repo_ok = !repo.is_empty() && repo.len() <= 100 && repo.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-')) && !repo.starts_with(['-', '.']) && !repo.contains("..");
    owner_ok && repo_ok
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
            "enum" | "command" | "system" | "record" => Err(bad(format!("{what}.{name}: {ty} needs an object"))),
            _ => Ok(()),
        };
    };
    only(o, &["type", "title", "values", "input", "target", "show", "min", "max", "default", "from", "optional", "editable"], &format!("{what}.{name}"))?;
    if !short(o.get("title"), 128) {
        return Err(bad(format!("{what}.{name}: title is a short text")));
    }
    for k in ["optional", "editable"] {
        if o.get(k).is_some_and(|v| !v.is_boolean()) {
            return Err(bad(format!("{what}.{name}: {k} is true or false")));
        }
    }
    if matches!(ty, "enum" | "command") {
        let values = enum_values(spec);
        let listed = o.get("values").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
        if values.is_empty() || values.len() != listed || values.len() > 64 || values.iter().any(|v| v.is_empty() || v.len() > 128 || v.starts_with('-') || v.chars().any(char::is_control)) {
            return Err(bad(format!("{what}.{name}: values lists 1 to 64 short texts that do not start with -")));
        }
        if ty == "command" && (values.iter().any(|v| !is_program(v)) || !o.get("target").and_then(Value::as_str).is_some_and(is_input_name)) {
            return Err(bad(format!("{what}.{name}: command needs target and values naming programs")));
        }
    } else if o.contains_key("values") {
        return Err(bad(format!("{what}.{name}: values goes with enum or command")));
    }
    if ty == "record" {
        if !o.get("input").and_then(Value::as_str).is_some_and(is_input_name) {
            return Err(bad(format!("{what}.{name}: record needs input (a table input)")));
        }
        if o.get("show").is_some_and(|s| !s.as_array().is_some_and(|a| a.len() <= 24 && a.iter().all(|x| short(Some(x), 128)))) {
            return Err(bad(format!("{what}.{name}: show lists field names")));
        }
    } else if o.contains_key("input") || o.contains_key("show") {
        return Err(bad(format!("{what}.{name}: input and show go with record")));
    }
    if ty == "system" && !o.get("target").and_then(Value::as_str).is_some_and(is_input_name) {
        return Err(bad(format!("{what}.{name}: system needs target")));
    }
    if !matches!(ty, "command" | "system") && o.contains_key("target") {
        return Err(bad(format!("{what}.{name}: target goes with command or system")));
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
    if o.contains_key("from") && (matches!(ty, "record" | "boolean") || !o.get("from").and_then(Value::as_str).and_then(|f| f.split_once('.')).is_some_and(|(p, f)| is_input_name(p) && !f.trim().is_empty())) {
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
        return if (min..=max).contains(&n) { Ok(json!(n)) } else { Err(refuse(&format!("between {min} and {max}"))) };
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
        "enum" | "command" => enum_values(spec).contains(&s),
        "system" => OSES.contains(&s),
        "id" => is_plain_id(s),
        "git_commit" => is_git_commit(s),
        "git_ref" => is_git_ref(s),
        "github_repo" => is_github_repo(s),
        "time" => is_time(s),
        _ => false,
    };
    if !ok {
        return Err(refuse(match ty {
            "record" => "a record id",
            "line" => "one line of at most 256 characters",
            "enum" | "command" => "one of its declared values",
            "system" => "linux, macos or windows",
            "id" => "letters, digits, . _ -",
            "git_commit" => "a full commit id",
            "git_ref" => "a branch or tag name",
            "github_repo" => "OWNER/REPO",
            "time" => "a UTC time such as 2026-01-31T08:00:00Z",
            _ => "a text",
        }));
    }
    Ok(json!(if ty == "git_commit" { s.to_ascii_lowercase() } else { s.to_string() }))
}

pub fn check_params(specs: &Value, given: &Value, what: &str) -> WsResult<Map<String, Value>> {
    let empty = Map::new();
    let specs = specs.as_object().unwrap_or(&empty);
    let given = match given {
        Value::Null => &empty,
        v => v.as_object().ok_or_else(|| unsafe_param(format!("{what} must be an object")))?,
    };
    if let Some(k) = given.keys().find(|k| !specs.contains_key(*k)) {
        return Err(unsafe_param(format!("{what} takes no parameter {k}")).with_data(json!({ "param": k })));
    }
    let mut out = Map::new();
    for (name, spec) in specs {
        match given.get(name).filter(|v| !v.is_null()).or_else(|| spec.get("default")) {
            Some(v) => {
                out.insert(name.clone(), check_param(name, spec, v)?);
            }
            None if spec["optional"] == json!(true) => {}
            None => return Err(unsafe_param(format!("{what} needs parameter {name}")).with_data(json!({ "param": name, "missing": true }))),
        }
    }
    Ok(out)
}

fn is_program(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && !s.starts_with('-') && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'/' | b'+' | b'-'))
}

#[derive(Debug, PartialEq)]
enum Part<'a> {
    Text(&'a str),
    Slot(&'a str),
}

fn parts(template: &str) -> Vec<Part<'_>> {
    let mut out = Vec::new();
    let mut rest = template;
    let mut from = 0;
    while let Some(i) = rest[from..].find('{').map(|i| i + from) {
        let slot = rest[i + 1..].find('}').map(|j| &rest[i + 1..i + 1 + j]).filter(|n| {
            let n = n.strip_prefix(FILE_REF).unwrap_or(n);
            !n.is_empty() && n.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_') && n.as_bytes()[0].is_ascii_lowercase()
        });
        match slot {
            Some(name) => {
                if i > 0 {
                    out.push(Part::Text(&rest[..i]));
                }
                out.push(Part::Slot(name));
                rest = &rest[i + name.len() + 2..];
                from = 0;
            }
            None => from = i + 1,
        }
    }
    if !rest.is_empty() {
        out.push(Part::Text(rest));
    }
    out
}

fn dynamic(template: &str) -> bool {
    parts(template).iter().any(|p| matches!(p, Part::Slot(n) if *n != RUN_ID))
}

fn program_name(argv0: &str) -> String {
    let base = argv0.rsplit(['/', '\\']).next().unwrap_or(argv0).to_ascii_lowercase();
    base.strip_suffix(".exe").map(str::to_string).unwrap_or(base)
}

pub fn runs_scripts(argv0: &str) -> bool {
    let p = program_name(argv0);
    let family = p.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    matches!(family, "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish" | "python" | "pypy" | "node" | "deno" | "bun" | "ruby" | "perl" | "php" | "lua" | "pwsh" | "powershell" | "cmd" | "wsl" | "ssh" | "su" | "sudo" | "env" | "xargs" | "osascript" | "awk" | "eval")
}

fn dynamic_script(argv: &[&str]) -> Option<String> {
    let p = program_name(argv[0]);
    let family = p.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.').to_string();
    let after = |i: usize| argv[i..].iter().find(|a| dynamic(a)).map(|a| a.to_string());
    match family.as_str() {
        "wsl" | "ssh" | "su" | "sudo" | "env" | "xargs" | "eval" => return after(1),
        "awk" => return argv.get(1).filter(|a| dynamic(a)).map(|a| a.to_string()),
        "cmd" => return argv.iter().position(|a| a.eq_ignore_ascii_case("/c") || a.eq_ignore_ascii_case("/k")).and_then(|i| after(i + 1)),
        "pwsh" | "powershell" => {
            for (i, a) in argv.iter().enumerate().skip(1) {
                let l = a.to_ascii_lowercase();
                let flag = l.trim_start_matches('-');
                if l.starts_with('-') && !flag.is_empty() && ("file".starts_with(flag)) {
                    return argv.get(i + 1).filter(|a| dynamic(a)).map(|a| a.to_string());
                }
                if l.starts_with('-') && !flag.is_empty() && ("command".starts_with(flag) || "encodedcommand".starts_with(flag) || flag == "ec") {
                    return after(i + 1);
                }
            }
            return after(1);
        }
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish" | "python" | "pypy" | "node" | "deno" | "bun" | "ruby" | "perl" | "php" | "lua" | "osascript" => {}
        _ => return None,
    }
    for (i, a) in argv.iter().enumerate().skip(1) {
        let script = match family.as_str() {
            "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish" => a.starts_with('-') && !a.starts_with("--") && a.contains('c'),
            "python" | "pypy" => a.starts_with('-') && !a.starts_with("--") && a.ends_with('c'),
            "node" | "bun" => matches!(*a, "-e" | "-p" | "-pe" | "--eval" | "--print"),
            "deno" => *a == "eval",
            "php" => *a == "-r",
            _ => a.starts_with('-') && !a.starts_with("--") && a.ends_with('e'),
        };
        if script {
            return argv.get(i + 1).filter(|a| dynamic(a)).map(|a| a.to_string());
        }
        if a.starts_with("--eval=") || a.starts_with("--print=") {
            return Some(a.to_string()).filter(|a| dynamic(a));
        }
        if !a.starts_with('-') {
            return Some(a.to_string()).filter(|a| dynamic(a));
        }
    }
    None
}

fn check_relative(path: &str, what: &str) -> WsResult<()> {
    let ok = !path.is_empty()
        && path.chars().count() <= 512
        && !path.starts_with(['/', '\\', '~'])
        && !path.contains([':', '\\', '\0', '"', '*', '?', '<', '>', '|'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|p| !p.is_empty() && p != "..");
    if ok {
        Ok(())
    } else {
        Err(bad(format!("{what}: a path relative to the work root, without .. and with / between its parts")))
    }
}

fn check_slots(template: &str, params: &Map<String, Value>, files: &Map<String, Value>, allow_text: bool, what: &str) -> WsResult<()> {
    for p in parts(template) {
        let Part::Slot(name) = p else { continue };
        if name == RUN_ID {
            continue;
        }
        if let Some(f) = name.strip_prefix(FILE_REF) {
            if !files.contains_key(f) {
                return Err(bad(format!("{what}: {{{name}}} names no file of this target")));
            }
            continue;
        }
        let Some(spec) = params.get(name) else {
            return Err(bad(format!("{what}: {{{name}}} is not a parameter of this action")));
        };
        match type_of(spec) {
            "text" if !allow_text => return Err(bad(format!("{what}: {{{name}}} is a text: pass it through a file, stdin or env"))),
            "line" if !allow_text && !template.starts_with("--") => return Err(bad(format!("{what}: {{{name}}} is a line: write it as --option={{{name}}}"))),
            _ => {}
        }
        if type_of(spec) == "line" && !allow_text && !template.contains('=') {
            return Err(bad(format!("{what}: {{{name}}} is a line: write it as --option={{{name}}}")));
        }
    }
    Ok(())
}

fn check_action(at: &str, a: &Value, files: &Map<String, Value>) -> WsResult<()> {
    let o = object(a, at)?;
    only(o, &["title", "argv", "params", "env", "stdin", "cwd", "timeout_secs", "max_calls", "quiet", "example"], at)?;
    if !short(o.get("title"), 128) {
        return Err(bad(format!("{at}: title is a short text")));
    }
    let empty = Map::new();
    let params = match o.get("params") {
        Some(p) => object(p, &format!("{at}.params"))?,
        None => &empty,
    };
    if params.len() > MAX_PARAMS {
        return Err(WsError::limit(format!("{at}: at most {MAX_PARAMS} parameters")));
    }
    for (name, spec) in params {
        check_param_spec(name, spec, ACTION_PARAM_TYPES, &format!("{at}.params"))?;
    }
    let argv: Vec<&str> = o.get("argv").and_then(Value::as_array).filter(|a| !a.is_empty() && a.len() <= MAX_ARGV).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if argv.is_empty() || argv.len() != o["argv"].as_array().map_or(0, Vec::len) {
        return Err(bad(format!("{at}.argv lists 1 to {MAX_ARGV} texts")));
    }
    if !is_program(argv[0]) {
        return Err(bad(format!("{at}.argv[0] is the program, written in full")));
    }
    for (i, x) in argv.iter().enumerate() {
        if x.chars().count() > MAX_ARG_CHARS || x.contains('\0') {
            return Err(bad(format!("{at}.argv[{i}] is too long")));
        }
        check_slots(x, params, files, false, &format!("{at}.argv[{i}]"))?;
    }
    if let Some(x) = dynamic_script(&argv) {
        return Err(bad(format!("{at}: {x:?} puts a parameter into a script that {} runs: pass it as a later argument of the script, or in env", argv[0])));
    }
    if let Some(env) = o.get("env") {
        let env = object(env, &format!("{at}.env"))?;
        for (k, v) in env {
            let name_ok = !k.is_empty() && k.len() <= 128 && k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') && !k.as_bytes()[0].is_ascii_digit();
            let Some(v) = v.as_str().filter(|v| name_ok && v.chars().count() <= MAX_ARG_CHARS && !v.contains('\0')) else {
                return Err(bad(format!("{at}.env.{k}: a variable name and a text")));
            };
            check_slots(v, params, files, true, &format!("{at}.env.{k}"))?;
        }
    }
    if let Some(s) = o.get("stdin") {
        if !s.as_str().is_some_and(|f| files.contains_key(f)) {
            return Err(bad(format!("{at}.stdin names a file of this target")));
        }
    }
    if let Some(c) = o.get("cwd") {
        let c = c.as_str().ok_or_else(|| bad(format!("{at}.cwd is a text")))?;
        check_relative(c, &format!("{at}.cwd"))?;
        check_slots(c, params, &empty, false, &format!("{at}.cwd"))?;
    }
    if o.get("timeout_secs").is_some_and(|t| !t.as_u64().is_some_and(|n| (1..=MAX_ACTION_SECS).contains(&n))) {
        return Err(bad(format!("{at}.timeout_secs is 1 to {MAX_ACTION_SECS}")));
    }
    if o.get("max_calls").is_some_and(|t| !t.as_u64().is_some_and(|n| (1..=MAX_ACTION_CALLS).contains(&n))) {
        return Err(bad(format!("{at}.max_calls is 1 to {MAX_ACTION_CALLS}")));
    }
    if o.get("quiet").is_some_and(|q| !q.is_boolean()) {
        return Err(bad(format!("{at}.quiet is true or false")));
    }
    if let Some(e) = o.get("example") {
        let e = object(e, &format!("{at}.example"))?;
        only(e, &["exit_code", "stdout", "stderr"], &format!("{at}.example"))?;
        let text = |k: &str| e.get(k).is_none_or(|v| v.as_str().is_some_and(|s| s.chars().count() <= DEFAULT_TEXT_CHARS));
        if !text("stdout") || !text("stderr") || e.get("exit_code").is_some_and(|c| c.as_i64().is_none()) {
            return Err(bad(format!("{at}.example: exit_code, stdout and stderr of a trial that reaches no device")));
        }
    }
    Ok(())
}

fn path_of(file: &Value) -> Option<&str> {
    file.as_str().or_else(|| file.get("path").and_then(Value::as_str))
}

pub fn target_oses(target: &Value) -> Vec<&str> {
    match target.get("os") {
        Some(Value::String(s)) => vec![s.as_str()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        _ => OSES.to_vec(),
    }
}

pub fn check_targets(manifest: &Map<String, Value>) -> WsResult<()> {
    let targets = object(manifest.get("targets").ok_or_else(|| bad("manifest.targets required (api_version 4)"))?, "manifest.targets")?;
    if targets.len() > MAX_TARGETS {
        return Err(WsError::limit(format!("at most {MAX_TARGETS} targets")));
    }
    for (alias, t) in targets {
        let at = format!("manifest.targets.{alias}");
        if !is_input_name(alias) {
            return Err(bad(format!("{at}: not a target name")));
        }
        let o = object(t, &at)?;
        only(o, &["title", "os", "actions", "files"], &at)?;
        if !short(o.get("title"), 128) {
            return Err(bad(format!("{at}: title is a short text")));
        }
        let oses = target_oses(t);
        if oses.is_empty() || oses.iter().any(|x| !OSES.contains(x)) || o.get("os").and_then(Value::as_array).is_some_and(|a| a.len() != oses.len()) {
            return Err(bad(format!("{at}.os is one or more of {}", OSES.join(", "))));
        }
        let empty = Map::new();
        let files = match o.get("files") {
            Some(f) => object(f, &format!("{at}.files"))?,
            None => &empty,
        };
        if files.len() > MAX_FILES {
            return Err(WsError::limit(format!("{at}: at most {MAX_FILES} files")));
        }
        for (name, file) in files {
            let what = format!("{at}.files.{name}");
            if let Some(f) = file.as_object() {
                only(f, &["path", "example"], &what)?;
                if f.get("example").is_some_and(|e| !e.as_str().is_some_and(|s| s.chars().count() <= DEFAULT_TEXT_CHARS)) {
                    return Err(bad(format!("{what}.example is the text a trial reads")));
                }
            }
            let path = path_of(file).filter(|_| is_input_name(name)).ok_or_else(|| bad(format!("{what}: a file name and its path")))?;
            check_relative(path, &what)?;
            check_slots(path, &empty, &empty, false, &what)?;
        }
        let actions = object(o.get("actions").ok_or_else(|| bad(format!("{at}.actions required")))?, &format!("{at}.actions"))?;
        if actions.is_empty() || actions.len() > MAX_ACTIONS {
            return Err(WsError::limit(format!("{at}: 1 to {MAX_ACTIONS} actions")));
        }
        for (name, a) in actions {
            if !is_input_name(name) {
                return Err(bad(format!("{at}.actions.{name}: not an action name")));
            }
            check_action(&format!("{at}.actions.{name}"), a, files)?;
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
        if type_of(spec) == "record" && !manifest.get("inputs").and_then(|i| i.get(spec["input"].as_str().unwrap_or(""))).is_some_and(|i| i["type_id"] == json!(crate::model::TYPE_TABLE)) {
            return Err(bad(format!("manifest.params.{name}: input names no declared table input")));
        }
        if let Some((p, f)) = spec["from"].as_str().and_then(|f| f.split_once('.')) {
            let of = params.get(p).filter(|r| type_of(r) == "record");
            let fields = of.and_then(|r| manifest["inputs"][r["input"].as_str().unwrap_or("")]["fields"].as_array());
            if !fields.is_some_and(|a| a.iter().any(|x| x["name"] == json!(f))) {
                return Err(bad(format!("manifest.params.{name}: from names no declared field of a record parameter")));
            }
        }
        if matches!(type_of(spec), "command" | "system") && !targets.contains_key(spec["target"].as_str().unwrap_or("")) {
            return Err(bad(format!("manifest.params.{name}: target names no declared target")));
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

pub fn system_of<'a>(manifest: &Value, alias: &str, params: &'a Map<String, Value>) -> Option<&'a str> {
    let (name, _) = manifest["params"].as_object()?.iter().find(|(_, s)| type_of(s) == "system" && s["target"] == json!(alias))?;
    params.get(name)?.as_str()
}

pub fn commands_of(manifest: &Value, alias: &str) -> (Vec<String>, Vec<String>) {
    let mut programs = BTreeSet::new();
    for a in manifest["targets"][alias]["actions"].as_object().into_iter().flatten().filter_map(|(_, a)| a["argv"][0].as_str()) {
        programs.insert(a.to_string());
    }
    let mut chosen = BTreeSet::new();
    for spec in manifest["params"].as_object().into_iter().flatten().map(|(_, s)| s).filter(|s| type_of(s) == "command" && s["target"] == json!(alias)) {
        chosen.extend(enum_values(spec).into_iter().map(str::to_string));
    }
    let required = programs.iter().filter(|p| !chosen.contains(*p)).cloned().collect();
    programs.extend(chosen);
    (programs.into_iter().collect(), required)
}

#[derive(Debug, Clone, Copy)]
pub struct Site<'a> {
    pub os: &'a str,
    pub root: &'a str,
    pub run_id: &'a str,
}

impl Site<'_> {
    fn windows(&self) -> bool {
        self.os == "windows"
    }

    fn join(&self, rel: &str) -> String {
        let sep = if self.windows() { '\\' } else { '/' };
        let base = self.root.trim_end_matches(['/', '\\']);
        rel.split('/').filter(|p| !p.is_empty() && *p != ".").fold(base.to_string(), |mut out, p| {
            out.push(sep);
            out.push_str(p);
            out
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rendered {
    pub argv: Vec<String>,
    pub cmd: String,
    pub cwd: String,
    pub env: BTreeMap<String, String>,
    pub stdin: Option<String>,
    pub timeout_secs: u64,
}

fn text_of(v: &Value) -> String {
    v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())
}

fn fill(template: &str, params: &Map<String, Value>, target: &Value, site: &Site<'_>) -> WsResult<String> {
    let mut out = String::new();
    for p in parts(template) {
        match p {
            Part::Text(t) => out.push_str(t),
            Part::Slot(RUN_ID) => out.push_str(site.run_id),
            Part::Slot(n) => match n.strip_prefix(FILE_REF) {
                Some(f) => out.push_str(&file_path(target, f, site)?),
                None => out.push_str(&text_of(params.get(n).ok_or_else(|| unsafe_param(format!("parameter {n} is missing")))?)),
            },
        }
    }
    Ok(out)
}

pub fn file_path(target: &Value, name: &str, site: &Site<'_>) -> WsResult<String> {
    let t = path_of(&target["files"][name]).ok_or_else(|| WsError::sub(Code::PermissionDenied, "FILE_NOT_DECLARED", format!("{name} is not a file this macro declared")))?;
    Ok(site.join(&fill(t, &Map::new(), target, site)?))
}

fn file_dirs(action: &Value, target: &Value, site: &Site<'_>) -> WsResult<BTreeSet<String>> {
    let argv = action["argv"].as_array().into_iter().flatten();
    let env = action["env"].as_object().into_iter().flatten().map(|(_, v)| v);
    let mut dirs = BTreeSet::new();
    for p in argv.chain(env).filter_map(Value::as_str).flat_map(parts) {
        if let Part::Slot(n) = p {
            if let Some(f) = n.strip_prefix(FILE_REF) {
                let path = file_path(target, f, site)?;
                dirs.insert(path[..path.rfind(['/', '\\']).unwrap_or(0)].to_string());
            }
        }
    }
    Ok(dirs)
}

fn quote_unix(s: &str) -> String {
    if !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'/' | b'-' | b'=' | b':' | b',' | b'+' | b'@' | b'%')) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn quote_windows(s: &str) -> WsResult<String> {
    if s.is_empty() || s.contains('"') || (s.contains(char::is_whitespace) && s.ends_with('\\')) || s.chars().any(char::is_control) {
        return Err(unsafe_param(format!("{s:?} cannot be passed to a program on Windows: use a file, stdin or env")));
    }
    let mut out = String::from("'");
    for c in s.chars() {
        out.push(c);
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            out.push(c);
        }
    }
    out.push('\'');
    Ok(out)
}

fn check_batch(action: &Value, params: &Map<String, Value>, program: &str) -> WsResult<()> {
    for part in action["argv"].as_array().into_iter().flatten().filter_map(Value::as_str).flat_map(parts) {
        let Part::Slot(name) = part else { continue };
        let value = params.get(name).map(text_of).unwrap_or_default();
        if let Some(c) = value.chars().find(|c| matches!(c, '&' | '|' | '<' | '>' | '^' | '%' | '!')) {
            return Err(unsafe_param(format!("{name} contains {c}, which Windows acts on when {program} is a batch file: pass it through a file, stdin or env, or name the program with .exe")));
        }
    }
    Ok(())
}

pub fn render_action(target: &Value, action: &str, params: &Value, site: &Site<'_>) -> WsResult<Rendered> {
    let a = target["actions"].get(action).filter(|a| a.is_object()).ok_or_else(|| WsError::sub(Code::PermissionDenied, "ACTION_NOT_DECLARED", format!("{action} is not an action this macro declared")))?;
    let params = check_params(&a["params"], params, &format!("action {action}"))?;
    let argv: Vec<String> = a["argv"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|t| fill(t, &params, target, site)).collect::<WsResult<_>>()?;
    if site.windows() && !argv[0].to_ascii_lowercase().ends_with(".exe") {
        check_batch(a, &params, &argv[0])?;
    }
    let mut env = BTreeMap::new();
    for (k, v) in a["env"].as_object().into_iter().flatten() {
        env.insert(k.clone(), fill(v.as_str().unwrap_or(""), &params, target, site)?);
    }
    let cwd = match a["cwd"].as_str() {
        Some(c) => site.join(&fill(c, &params, target, site)?),
        None => site.join(""),
    };
    let stdin = a["stdin"].as_str().map(|f| file_path(target, f, site)).transpose()?;
    let quiet = match (a["quiet"] == json!(true), site.windows()) {
        (false, _) => "",
        (true, false) => " > /dev/null 2>&1",
        (true, true) => " *> $null",
    };
    let dirs = file_dirs(a, target, site)?;
    let cmd = if site.windows() {
        let made = dirs.iter().map(|d| Ok(format!("New-Item -ItemType Directory -Force -Path {} | Out-Null; ", quote_windows(d)?))).collect::<WsResult<String>>()?;
        let line = argv.iter().map(|x| quote_windows(x)).collect::<WsResult<Vec<_>>>()?.join(" ");
        let run = match &stdin {
            Some(p) => format!("Get-Content -Raw -Encoding UTF8 -LiteralPath {} | & {line}", quote_windows(p)?),
            None => format!("& {line}"),
        };
        format!("{made}$global:LASTEXITCODE = 127; {run}{quiet}; exit $LASTEXITCODE")
    } else {
        let made = dirs.iter().map(|d| format!("mkdir -p {} && ", quote_unix(d))).collect::<String>();
        let line = format!("{made}{}", argv.iter().map(|x| quote_unix(x)).collect::<Vec<_>>().join(" "));
        match &stdin {
            Some(p) => format!("{line} < {}{quiet}", quote_unix(p)),
            None => format!("{line} < /dev/null{quiet}"),
        }
    };
    let size = cmd.len() + env.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>();
    if size > MAX_COMMAND_BYTES {
        return Err(unsafe_param(format!("the command of {action} is {size} bytes, over the limit of {MAX_COMMAND_BYTES}: pass long texts through a file")));
    }
    Ok(Rendered { argv, cmd, cwd, env, stdin, timeout_secs: a["timeout_secs"].as_u64().unwrap_or(DEFAULT_ACTION_SECS) })
}

pub fn max_calls(target: &Value, action: &str) -> u64 {
    target["actions"][action]["max_calls"].as_u64().unwrap_or(1)
}

pub fn step_digest(kind: &str, alias: &str, action: &str, params: &Value) -> String {
    let v = json!({ "kind": kind, "target": alias, "action": action, "params": params });
    sha256_hex(canonical_json(&v).unwrap_or_default().as_bytes())[..32].to_string()
}

const SECRET_PREFIXES: &[(&str, usize)] = &[
    ("github_pat_", 20), ("ghp_", 20), ("gho_", 20), ("ghu_", 20), ("ghs_", 20), ("ghr_", 20), ("glpat-", 16), ("sk-", 20), ("xoxb-", 16), ("xoxp-", 16), ("AKIA", 16), ("eyJ", 60),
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
            if let Some((_, _)) = SECRET_PREFIXES.iter().find(|(p, min)| rest.starts_with(p) && rest[p.len()..].chars().take_while(|c| token_char(*c)).count() >= *min) {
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

    fn manifest(target: Value) -> Map<String, Value> {
        json!({ "targets": { "dev": target } }).as_object().unwrap().clone()
    }

    fn action(a: Value) -> WsResult<()> {
        check_targets(&manifest(json!({ "actions": { "a": a }, "files": { "prompt": "runs/{run_id}/prompt.md" } })))
    }

    fn site(os: &'static str) -> Site<'static> {
        Site { os, root: if os == "windows" { "C:\\work" } else { "/srv/work/" }, run_id: "run_1" }
    }

    #[test]
    fn declared_actions() {
        action(json!({ "argv": ["git", "worktree", "add", "--detach", "../runs/{run_id}", "{commit}"], "params": { "commit": "git_commit" }, "cwd": "app", "timeout_secs": 60, "max_calls": 1 })).unwrap();
        action(json!({ "argv": ["gh", "api", "repos/{repo}/issues?since={since}", "--jq=.[] | { number: .number, title: .title }"], "params": { "repo": "github_repo", "since": "time" } })).unwrap();
        action(json!({ "argv": ["gh", "issue", "create", "--title={title}", "--body-file={file:prompt}"], "params": { "title": "line" } })).unwrap();
        action(json!({ "argv": ["codex", "exec", "-"], "stdin": "prompt" })).unwrap();
        action(json!({ "argv": ["bash", "-c", "echo \"$1\"", "x", "{id}"], "params": { "id": "id" } })).unwrap();
        action(json!({ "argv": ["bash", "-c", "echo \"$T\""], "params": { "t": "text" }, "env": { "T": "{t}" } })).unwrap();
        for (a, why) in [
            (json!({ "argv": ["git", "{x}"] }), "not a parameter"),
            (json!({ "argv": ["{x}"], "params": { "x": "id" } }), "program"),
            (json!({ "argv": ["git", "{x}"], "params": { "x": "text" } }), "through a file"),
            (json!({ "argv": ["git", "{x}"], "params": { "x": "line" } }), "--option="),
            (json!({ "argv": ["bash", "-c", "echo {x}"], "params": { "x": "id" } }), "into a script"),
            (json!({ "argv": ["bash", "-lc", "echo {x}"], "params": { "x": "id" } }), "into a script"),
            (json!({ "argv": ["/usr/bin/python3.12", "-c", "print('{x}')"], "params": { "x": "id" } }), "into a script"),
            (json!({ "argv": ["node", "--eval={x}"], "params": { "x": "id" } }), "into a script"),
            (json!({ "argv": ["pwsh", "-NoProfile", "-Command", "Get-Item", "{x}"], "params": { "x": "id" } }), "into a script"),
            (json!({ "argv": ["cmd", "/c", "dir", "{x}"], "params": { "x": "id" } }), "into a script"),
            (json!({ "argv": ["ssh", "host", "ls {x}"], "params": { "x": "id" } }), "into a script"),
            (json!({ "argv": ["bash", "{x}"], "params": { "x": "id" } }), "into a script"),
            (json!({ "argv": ["git"], "cwd": "../x" }), "relative"),
            (json!({ "argv": ["git"], "cwd": "/etc" }), "relative"),
            (json!({ "argv": ["git"], "stdin": "nope" }), "names a file"),
            (json!({ "argv": ["git"], "timeout_secs": 7200 }), "timeout_secs"),
            (json!({ "argv": ["git"], "shell": true }), "unknown key"),
        ] {
            let e = action(a.clone()).unwrap_err();
            assert!(e.detail.contains(why), "{a}: {}", e.detail);
        }
        action(json!({ "argv": ["pwsh", "-File", "build.ps1", "{x}"], "params": { "x": "id" } })).unwrap();
        action(json!({ "argv": ["python3", "tool.py", "{x}"], "params": { "x": "id" } })).unwrap();
    }

    #[test]
    fn macro_parameters() {
        let m = |params: Value| {
            let mut m = manifest(json!({ "os": ["linux", "windows"], "actions": { "git": { "argv": ["git", "status"] }, "codex": { "argv": ["codex", "exec"] }, "claude": { "argv": ["claude", "-p"] } } }));
            m.insert("inputs".into(), json!({ "plan": { "entity_id": "plan-data", "type_id": crate::model::TYPE_TABLE } }));
            m.insert("params".into(), params);
            m
        };
        let ok = m(json!({ "todo": { "type": "record", "input": "plan", "show": ["标题"] }, "tool": { "type": "command", "target": "dev", "values": ["codex", "claude"] }, "prompt": { "type": "text", "editable": true } })); // i18n-exempt: test data
        check_targets(&ok).unwrap();
        assert_eq!(commands_of(&Value::Object(ok), "dev"), (vec!["claude".into(), "codex".into(), "git".into()], vec!["git".to_string()]));
        assert!(check_targets(&m(json!({ "todo": { "type": "record", "input": "other" } }))).is_err());
        assert!(check_targets(&m(json!({ "tool": { "type": "command", "target": "x", "values": ["codex"] } }))).is_err());
        assert!(check_targets(&m(json!({ "run_id": "id" }))).is_err());
        let os = m(json!({ "os": { "type": "system", "target": "dev", "default": "linux" } }));
        check_targets(&os).unwrap();
        let given = check_params(&os["params"], &json!({ "os": "macos" }), "run").unwrap();
        assert_eq!((system_of(&Value::Object(os.clone()), "dev", &given), system_of(&Value::Object(os), "ood", &given)), (Some("macos"), None));
        assert!(check_targets(&m(json!({ "os": { "type": "system" } }))).is_err());
        assert!(check_param("os", &json!({ "type": "system", "target": "dev" }), &json!("beos")).is_err());
        let specs = json!({ "n": { "type": "integer", "max": 9 }, "who": { "type": "enum", "values": ["a", "b"], "default": "a" }, "note": { "type": "text", "optional": true } });
        assert_eq!(Value::Object(check_params(&specs, &json!({ "n": 3 }), "run").unwrap()), json!({ "n": 3, "who": "a" }));
        for (v, name) in [(json!({ "n": 10 }), "n"), (json!({ "n": 1, "who": "c" }), "who"), (json!({ "n": 1, "x": 1 }), "x"), (json!({}), "n"), (json!({ "n": "1" }), "n")] {
            let e = check_params(&specs, &v, "run").unwrap_err();
            assert_eq!((e.sub, e.data.unwrap()["param"].clone()), (Some("PARAM_REFUSED"), json!(name)));
        }
    }

    #[test]
    fn value_types() {
        let ok = |t: &str, v: &str| check_param("x", &json!(t), &json!(v)).is_ok();
        assert_eq!(check_param("x", &json!("integer"), &json!(20_123_456_789_i64)).unwrap(), json!(20_123_456_789_i64));
        assert!(check_param("x", &json!("integer"), &json!(1_i64 << 53)).is_err() && check_param("x", &json!("integer"), &json!(-1)).is_err());
        assert!(ok("git_ref", "feature/DEV-1_a") && !ok("git_ref", "-x") && !ok("git_ref", "a..b") && !ok("git_ref", "a b") && !ok("git_ref", "a;b") && !ok("git_ref", "x.lock") && !ok("git_ref", "+main"));
        assert!(ok("github_repo", "acme/app.js") && !ok("github_repo", "acme") && !ok("github_repo", "acme/app/x") && !ok("github_repo", "../app") && !ok("github_repo", "-a/b"));
        assert!(ok("git_commit", &"A".repeat(40)) && !ok("git_commit", "abc1234"));
        assert_eq!(check_param("x", &json!("git_commit"), &json!("A".repeat(40))).unwrap(), json!("a".repeat(40)));
        assert!(ok("time", "2026-01-31T08:00:00Z") && !ok("time", "2026-01-31"));
        assert!(ok("id", "todo-1.a") && !ok("id", "../x") && !ok("id", "-x") && !ok("id", "a/b"));
        assert!(ok("line", "修复 \"登录\"; rm -rf /") && !ok("line", "a\nb")); // i18n-exempt: test data
    }

    #[test]
    fn rendered_for_each_system() {
        let t = json!({ "files": { "prompt": { "path": "runs/{run_id}/a b.md", "example": "x" } }, "actions": {
            "add": { "argv": ["git", "worktree", "add", "../runs/{run_id}", "{commit}"], "params": { "commit": "git_commit" }, "cwd": "app" },
            "new": { "argv": ["gh", "issue", "create", "--title={title}", "--body-file={file:prompt}"], "params": { "title": "line" }, "env": { "GH_PROMPT_DISABLED": "1" } },
            "ask": { "argv": ["codex", "exec", "-"], "stdin": "prompt", "cwd": "trees/{todo}", "params": { "todo": "id" }, "timeout_secs": 900 },
            "login": { "argv": ["gh", "auth", "status"], "quiet": true } } });
        let c = "b".repeat(40);
        assert_eq!(render_action(&t, "login", &json!({}), &site("linux")).unwrap().cmd, "gh auth status < /dev/null > /dev/null 2>&1");
        assert!(render_action(&t, "login", &json!({}), &site("windows")).unwrap().cmd.contains("& 'gh' 'auth' 'status' *> $null; exit $LASTEXITCODE"));
        let r = render_action(&t, "add", &json!({ "commit": c }), &site("linux")).unwrap();
        assert_eq!((r.cmd.as_str(), r.cwd.as_str(), r.timeout_secs), (format!("git worktree add ../runs/run_1 {c} < /dev/null").as_str(), "/srv/work/app", DEFAULT_ACTION_SECS));
        let r = render_action(&t, "new", &json!({ "title": "it's $(id) `x`" }), &site("linux")).unwrap();
        assert_eq!(r.cmd, "mkdir -p /srv/work/runs/run_1 && gh issue create '--title=it'\\''s $(id) `x`' '--body-file=/srv/work/runs/run_1/a b.md' < /dev/null");
        assert_eq!((r.cwd.as_str(), r.env["GH_PROMPT_DISABLED"].as_str()), ("/srv/work", "1"));
        let r = render_action(&t, "ask", &json!({ "todo": "t1" }), &site("macos")).unwrap();
        assert_eq!((r.cmd.as_str(), r.cwd.as_str(), r.timeout_secs), ("codex exec - < '/srv/work/runs/run_1/a b.md'", "/srv/work/trees/t1", 900));
        let r = render_action(&t, "ask", &json!({ "todo": "t1" }), &site("windows")).unwrap();
        assert!(r.cmd.contains("Get-Content -Raw -Encoding UTF8 -LiteralPath 'C:\\work\\runs\\run_1\\a b.md' | & 'codex' 'exec' '-'; exit $LASTEXITCODE"), "{}", r.cmd);
        assert!(!r.cmd.contains("OutputEncoding"), "{}", r.cmd);
        assert_eq!(r.cwd, "C:\\work\\trees\\t1");
        let r = render_action(&t, "new", &json!({ "title": "it’s 'ok'; $x" }), &site("windows")).unwrap();
        assert!(r.cmd.contains("'--title=it’’s ''ok''; $x'"), "{}", r.cmd);
        assert_eq!(render_action(&t, "new", &json!({ "title": "say \"hi\"" }), &site("windows")).unwrap_err().sub, Some("PARAM_REFUSED"));
        assert_eq!(render_action(&t, "new", &json!({ "title": "x&whoami" }), &site("windows")).unwrap_err().sub, Some("PARAM_REFUSED"));
        render_action(&t, "new", &json!({ "title": "x&whoami" }), &site("linux")).unwrap();
        let mut exe = t.clone();
        exe["actions"]["new"]["argv"][0] = json!("gh.exe");
        render_action(&exe, "new", &json!({ "title": "x&whoami" }), &site("windows")).unwrap();
        assert_eq!(render_action(&t, "nope", &json!({}), &site("linux")).unwrap_err().sub, Some("ACTION_NOT_DECLARED"));
        assert_eq!(render_action(&t, "add", &json!({ "commit": "HEAD" }), &site("linux")).unwrap_err().sub, Some("PARAM_REFUSED"));
        assert_eq!(render_action(&t, "add", &json!({ "commit": c, "cwd": "/" }), &site("linux")).unwrap_err().sub, Some("PARAM_REFUSED"));
        assert_eq!(file_path(&t, "other", &site("linux")).unwrap_err().sub, Some("FILE_NOT_DECLARED"));
    }

    #[test]
    fn secrets_are_removed() {
        let t = format!("token ghp_{} done\nAuthorization: Bearer abc.def\nhttps://user:pw@github.com/a/b and sk-short\n", "a".repeat(36));
        assert_eq!(redact(&t), "token [redacted] done\nAuthorization: Bearer [redacted]\nhttps://[redacted]@github.com/a/b and sk-short\n");
        assert_eq!(redact("a\n-----BEGIN OPENSSH PRIVATE KEY-----\nxx\n-----END OPENSSH PRIVATE KEY-----\nb"), "a\n[redacted]\nb");
        assert_eq!(redact("ok 正常 mail a@b.c"), "ok 正常 mail a@b.c"); // i18n-exempt: test data
    }
}
