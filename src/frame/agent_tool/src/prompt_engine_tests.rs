use super::*;
use serde_json::json;
use std::sync::Mutex;
use tempfile::tempdir;

struct StaticLoader {
    values: HashMap<String, Json>,
    calls: Mutex<Vec<String>>,
}

impl StaticLoader {
    fn new(values: HashMap<String, Json>) -> Self {
        Self {
            values,
            calls: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl ValueLoader for StaticLoader {
    async fn load(&self, expr: &str) -> Result<Option<Json>, RenderError> {
        self.calls.lock().unwrap().push(expr.to_string());
        Ok(self.values.get(expr).cloned())
    }
}

#[tokio::test]
async fn generic_filters() {
    let engine = PromptRenderEngine::with_defaults();
    let vars = RenderVars::new()
        .with_var("t", "a <b> & \"c\"\n  next")
        .with_var("empty", "")
        .with_var("list", json!(["x", "y"]))
        .with_var("obj", json!({"k": 1}))
        .with_var("at", "2026-10-02T08:05:00+08:00")
        .with_var("ms", 1_790_899_200_000u64);
    let r = |tpl: &'static str| {
        let engine = &engine;
        let vars = &vars;
        async move {
            engine
                .render(tpl, vars, &NullValueLoader)
                .await
                .map(|r| r.rendered)
        }
    };
    assert_eq!(r("{{ t | xml }}").await.unwrap(), "a &lt;b&gt; &amp; \"c\"\n  next");
    assert_eq!(
        r("{{ t | attr }}").await.unwrap(),
        "a &lt;b&gt; &amp; &quot;c&quot;\n  next"
    );
    assert_eq!(r("{{ t | oneline }}").await.unwrap(), "a <b> & \"c\" next");
    assert_eq!(r("{{ t | truncate: 3 }}").await.unwrap(), "a …");
    assert_eq!(r("{{ t | quote }}").await.unwrap(), "> a <b> & \"c\"\n>   next");
    assert_eq!(r("{{ empty | default: \"unknown\" }}").await.unwrap(), "unknown");
    assert_eq!(r("{{ list | join: \", \" }}").await.unwrap(), "x, y");
    assert_eq!(r("{{ obj | json }}").await.unwrap(), "{\"k\":1}");
    assert_eq!(r("{{ at | time: \"%H:%M\" }}").await.unwrap(), "00:05");
    assert_eq!(r("{{ ms | time: \"%Y-%m-%d\" }}").await.unwrap(), "2026-10-02");
    assert_eq!(r("{{ empty | time: \"%H\" }}").await.unwrap(), "");
    assert!(r("{{ t | time: \"%H\" }}").await.is_err());
}

#[tokio::test]
async fn render_format_uses_host_formats_only() {
    let ext = RenderExtensions::new()
        .with_format("todo.summary_xml", |v| match v {
            Json::Null => Ok(String::new()),
            Json::Object(m) => Ok(format!(
                "<todo>{}</todo>",
                escape_xml_text(m.get("title").and_then(Json::as_str).unwrap_or_default())
            )),
            _ => Err("expected a todo object".to_string()),
        })
        .with_filter("shout", |v| Ok(v.as_str().unwrap_or_default().to_uppercase()));
    let engine = PromptRenderEngine::new(EngineConfig {
        extensions: ext,
        ..EngineConfig::default()
    });
    let vars = RenderVars::new()
        .with_var("todo", json!({"title": "fix <it>"}))
        .with_var("none", Json::Null)
        .with_var("s", "x");
    let ok = engine
        .render(
            "{{ todo | render_format: \"todo.summary_xml\" }}|{{ none | render_format: \"todo.summary_xml\" }}|{{ s | shout }}",
            &vars,
            &NullValueLoader,
        )
        .await
        .unwrap();
    assert_eq!(ok.rendered, "<todo>fix &lt;it&gt;</todo>||X");
    // unknown format / wrong shape are template errors
    assert!(engine
        .render("{{ todo | render_format: \"nope\" }}", &vars, &NullValueLoader)
        .await
        .is_err());
    assert!(engine
        .render("{{ s | render_format: \"todo.summary_xml\" }}", &vars, &NullValueLoader)
        .await
        .is_err());
}

static WARNINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct CaptureWarnings;

impl log::Log for CaptureWarnings {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Warn
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            WARNINGS.lock().unwrap().push(r.args().to_string());
        }
    }
    fn flush(&self) {}
}

/// The warnings logged so far that name `template`.
fn warnings_of(template: &str) -> Vec<String> {
    let _ = log::set_logger(&CaptureWarnings);
    log::set_max_level(log::LevelFilter::Warn);
    let tag = format!("`{template}`");
    WARNINGS.lock().unwrap().iter().filter(|w| w.contains(&tag)).cloned().collect()
}

fn named(name: &str, extensions: RenderExtensions) -> PromptRenderEngine {
    warnings_of(name);
    PromptRenderEngine::new(EngineConfig { name: name.into(), extensions, ..EngineConfig::default() })
}

#[tokio::test]
async fn an_object_shows_two_lines_of_its_own_fields() {
    let engine = named("t.readable", RenderExtensions::new());
    let mut vars = RenderVars::new()
        .with_var("goal", json!({"goal_id": "g-1", "title": "Weekly <report>", "status": "active", "objective": "x"}))
        .with_var("ws", json!({"name": "site", "description": "the\n  blog"}))
        .with_var("mail", json!({"subject": "Hi", "summary": "", "description": "lunch"}));
    vars.env.insert("goal".into(), vars.vars["goal"].clone());
    let r = engine
        .render(
            "{{ goal }}|{{ ws }}|{{ mail }}|{{ goal | xml }}|{{ goal | oneline }}|{{ goal | truncate: 8 }}|__ENV($goal)__",
            &vars,
            &NullValueLoader,
        )
        .await
        .unwrap();
    assert_eq!(
        r.rendered,
        "Weekly <report>\nstatus: active|site\ndescription: the blog|Hi\ndescription: lunch|Weekly &lt;report&gt;\nstatus: active|Weekly <report> status: active|Weekly …|Weekly <report>\nstatus: active"
    );
    assert_eq!(r.stats.json_fallback, 0);
    assert!(warnings_of("t.readable").is_empty());
}

#[tokio::test]
async fn an_object_without_readable_fields_is_json_logged_and_counted() {
    let engine = named("t.fallback", RenderExtensions::new());
    let vars = RenderVars::new().with_var("cfg", json!({"inner": {"k": 1}, "list": [{"k": 2}]}));
    let r = engine
        .render("{{ cfg.inner }}|{{ cfg.list | xml }}|__ENV($cfg.inner)__", &vars, &NullValueLoader)
        .await
        .unwrap();
    assert_eq!(r.rendered, "{\"k\":1}|[{\"k\":2}]|{\"k\":1}");
    assert_eq!(r.stats.json_fallback, 3);
    let warnings = warnings_of("t.fallback");
    assert_eq!(warnings.len(), 3, "{warnings:?}");
    assert!(warnings.iter().filter(|w| w.contains("`cfg.inner`")).count() == 2, "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("`cfg.list`")), "{warnings:?}");
    // Too large for the budget: head and tail of the JSON.
    let big = RenderVars::new().with_var("blob", json!({"data": "x".repeat(200 * 1024)}));
    let r = engine.render("{{ blob }}", &big, &NullValueLoader).await.unwrap();
    assert!(r.rendered.len() < 70 * 1024 && r.rendered.contains("bytes omitted"), "{}", r.rendered.len());
}

#[tokio::test]
async fn an_array_is_one_line_per_element() {
    let engine = named("t.array", RenderExtensions::new());
    let vars = RenderVars::new()
        .with_var("tags", json!(["a", "b\n c", 3, null]))
        .with_var("goals", json!([{"title": "x", "status": "active"}, {"name": "y"}, ["p", "q"]]))
        .with_var("empty", json!([]));
    let r = engine
        .render("{{ tags }}|{{ goals }}|{{ empty }}|{{ goals | join: \"; \" }}", &vars, &NullValueLoader)
        .await
        .unwrap();
    assert_eq!(r.rendered, "a\nb c\n3|x — status: active\ny\np, q||x\nstatus: active; y; p\nq");
    assert_eq!(r.stats.json_fallback, 0);
}

#[tokio::test]
async fn json_filter_is_explicit_and_not_logged() {
    let engine = named("t.json", RenderExtensions::new());
    let vars = RenderVars::new().with_var("o", json!({"k": [1, 2]}));
    let r = engine.render("{{ o | json }}", &vars, &NullValueLoader).await.unwrap();
    assert_eq!(r.rendered, "{\"k\":[1,2]}");
    assert_eq!(r.stats.json_fallback, 0);
    assert!(warnings_of("t.json").is_empty());
}

#[tokio::test]
async fn a_registered_default_format_renders_its_objects() {
    let ext = RenderExtensions::new()
        .with_format("todo.line", |v| Ok(format!("[{}] {}", v["todo_id"].as_str().unwrap_or_default(), v["title"].as_str().unwrap_or_default())))
        .with_default_format("todo.line", |v| v.get("todo_id").is_some());
    let engine = named("t.registered", ext);
    let vars = RenderVars::new()
        .with_var("todo", json!({"todo_id": "T1", "title": "fix"}))
        .with_var("todos", json!([{"todo_id": "T1", "title": "fix"}, {"todo_id": "T2", "title": "test"}]));
    let r = engine.render("{{ todo }}|{{ todos }}|{{ todo | json }}", &vars, &NullValueLoader).await.unwrap();
    assert_eq!(r.rendered, "[T1] fix|[T1] fix\n[T2] test|{\"title\":\"fix\",\"todo_id\":\"T1\"}");
}

#[tokio::test]
async fn a_handover_process_result_renders() {
    let engine = named("t.handover", RenderExtensions::new());
    let vars = RenderVars::new().with_var(
        "handover",
        json!({"to": "plan", "process_result": {"behavior": "check", "status": "ok", "result": "done", "submission": "{\"n\":1}"}}),
    );
    let r = engine.render("{{ handover.process_result }}", &vars, &NullValueLoader).await.unwrap();
    assert_eq!(r.rendered, "status: ok");
}

#[tokio::test]
async fn renders_plain_placeholder() {
    let engine = PromptRenderEngine::with_defaults();
    let mut vars = RenderVars::new();
    vars.vars
        .insert("name".to_string(), Json::String("alice".to_string()));
    let result = engine
        .render("hi {{ name }}", &vars, &NullValueLoader)
        .await
        .unwrap();
    assert_eq!(result.rendered, "hi alice");
    assert!(!result.truncated);
}

#[tokio::test]
async fn escapes_literal_braces() {
    let engine = PromptRenderEngine::with_defaults();
    let result = engine
        .render(
            r"keep \{{ raw \}} pass",
            &RenderVars::new(),
            &NullValueLoader,
        )
        .await
        .unwrap();
    assert_eq!(result.rendered, "keep {{ raw }} pass");
}

#[tokio::test]
async fn env_directive_hits_static_then_loader() {
    let engine = PromptRenderEngine::with_defaults();
    let mut vars = RenderVars::new();
    vars.env
        .insert("session_id".to_string(), Json::String("s-1".to_string()));
    let loader = StaticLoader::new(HashMap::new());
    let result = engine
        .render("id=__ENV($session_id)__", &vars, &loader)
        .await
        .unwrap();
    assert_eq!(result.rendered, "id=s-1");
    assert_eq!(result.stats.env_expanded, 1);
    assert_eq!(result.stats.env_not_found, 0);
}

#[tokio::test]
async fn env_directive_dotted_path() {
    let engine = PromptRenderEngine::with_defaults();
    let mut vars = RenderVars::new();
    vars.env.insert(
        "owner".to_string(),
        json!({ "name": "bob", "did": "did:test:1" }),
    );
    let result = engine
        .render("name=__ENV($owner.name)__", &vars, &NullValueLoader)
        .await
        .unwrap();
    assert_eq!(result.rendered, "name=bob");
}

#[tokio::test]
async fn env_directive_miss_counted() {
    let engine = PromptRenderEngine::with_defaults();
    let result = engine
        .render("v=__ENV($missing)__!", &RenderVars::new(), &NullValueLoader)
        .await
        .unwrap();
    assert_eq!(result.stats.env_not_found, 1);
    assert!(result.rendered.starts_with("v=<!-- __ENV__"));
    assert!(result.rendered.ends_with("-->!"));
}

#[tokio::test]
async fn var_directive_resolves_and_substitutes() {
    let engine = PromptRenderEngine::with_defaults();
    let mut values = HashMap::new();
    values.insert(
        "session_title".to_string(),
        Json::String("hello world".to_string()),
    );
    let loader = StaticLoader::new(values);
    let template = "__VAR(title, $session_title)__title={{ title }}";
    let result = engine
        .render(template, &RenderVars::new(), &loader)
        .await
        .unwrap();
    assert_eq!(result.rendered, "title=hello world");
    assert_eq!(result.stats.var_registered, 1);
    assert_eq!(result.resolved_vars.get("title"), Some(&true));
}

#[tokio::test]
async fn auto_var_for_plain_placeholder() {
    let engine = PromptRenderEngine::with_defaults();
    let mut values = HashMap::new();
    values.insert("user".to_string(), Json::String("zoe".to_string()));
    let loader = StaticLoader::new(values);
    let result = engine
        .render("hi {{ user }}", &RenderVars::new(), &loader)
        .await
        .unwrap();
    assert_eq!(result.rendered, "hi zoe");
}

#[tokio::test]
async fn var_failure_counted_not_fatal() {
    let engine = PromptRenderEngine::with_defaults();
    let loader = StaticLoader::new(HashMap::new());
    let template = "__VAR(t, $nope)__[{{ t }}]";
    let result = engine
        .render(template, &RenderVars::new(), &loader)
        .await
        .unwrap();
    assert_eq!(result.stats.var_failed, 1);
    assert_eq!(result.resolved_vars.get("t"), Some(&false));
    assert_eq!(result.rendered, "[]");
}

#[tokio::test]
async fn include_disabled_when_no_roots() {
    let engine = PromptRenderEngine::with_defaults();
    let result = engine
        .render(
            "before __INCLUDE(/tmp/foo)__ after",
            &RenderVars::new(),
            &NullValueLoader,
        )
        .await
        .unwrap();
    assert_eq!(result.stats.content_failed, 1);
    assert!(result.rendered.contains("__INCLUDE__ failed"));
}

#[tokio::test]
async fn include_loads_and_recurses() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("inc.txt");
    std::fs::write(&path, "INNER {{ name }}").unwrap();

    let cfg = EngineConfig {
        include_roots: vec![dir.path().to_path_buf()],
        ..EngineConfig::default()
    };
    let engine = PromptRenderEngine::new(cfg);
    let mut vars = RenderVars::new();
    vars.vars
        .insert("name".to_string(), Json::String("x".to_string()));
    let template = format!("[__INCLUDE({})__]", path.display());
    let result = engine
        .render(&template, &vars, &NullValueLoader)
        .await
        .unwrap();
    assert_eq!(result.rendered, "[INNER x]");
    assert_eq!(result.stats.content_loaded, 1);
}

#[tokio::test]
async fn include_resolves_relative_path_under_roots() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("role.md"), "ROLE").unwrap();
    let snippets = dir.path().join("behaviors");
    std::fs::create_dir(&snippets).unwrap();
    std::fs::write(snippets.join("rule.inc"), "RULE __INCLUDE(./nested.inc)__").unwrap();
    std::fs::write(snippets.join("nested.inc"), "NESTED").unwrap();

    let cfg = EngineConfig {
        include_root: Some(dir.path().to_path_buf()),
        template_dir: Some(snippets),
        include_roots: vec![dir.path().to_path_buf()],
        ..EngineConfig::default()
    };
    let engine = PromptRenderEngine::new(cfg);
    let result = engine
        .render(
            "__INCLUDE(/role.md)__\n__INCLUDE(./rule.inc)__",
            &RenderVars::new(),
            &NullValueLoader,
        )
        .await
        .unwrap();
    assert_eq!(result.rendered, "ROLE\nRULE NESTED");
    assert_eq!(result.stats.content_loaded, 3);
}

#[tokio::test]
async fn include_rejects_relative_parent_escape() {
    let dir = tempdir().unwrap();
    let cfg = EngineConfig {
        include_roots: vec![dir.path().to_path_buf()],
        ..EngineConfig::default()
    };
    let engine = PromptRenderEngine::new(cfg);
    let result = engine
        .render(
            "__INCLUDE(../secret.txt)__",
            &RenderVars::new(),
            &NullValueLoader,
        )
        .await
        .unwrap();
    assert_eq!(result.stats.content_failed, 1);
    assert!(result.rendered.contains("cannot contain `..`"));
}

#[tokio::test]
async fn include_rejects_relative_path_without_template_dir() {
    let dir = tempdir().unwrap();
    let cfg = EngineConfig {
        include_roots: vec![dir.path().to_path_buf()],
        ..EngineConfig::default()
    };
    let engine = PromptRenderEngine::new(cfg);
    let result = engine
        .render("__INCLUDE(role.md)__", &RenderVars::new(), &NullValueLoader)
        .await
        .unwrap();
    assert_eq!(result.stats.content_failed, 1);
    assert!(result.rendered.contains("current template directory"));
}

#[tokio::test]
async fn include_rejects_outside_root() {
    let dir = tempdir().unwrap();
    let outside = tempdir().unwrap();
    let path = outside.path().join("escape.txt");
    std::fs::write(&path, "nope").unwrap();
    let cfg = EngineConfig {
        include_roots: vec![dir.path().to_path_buf()],
        ..EngineConfig::default()
    };
    let engine = PromptRenderEngine::new(cfg);
    let template = format!("__INCLUDE({})__", path.display());
    let result = engine
        .render(&template, &RenderVars::new(), &NullValueLoader)
        .await
        .unwrap();
    assert_eq!(result.stats.content_failed, 1);
    assert!(result.rendered.contains("not under any include_roots"));
}

#[tokio::test]
async fn include_byte_cap_truncates() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("big.txt");
    std::fs::write(&path, "x".repeat(1024)).unwrap();
    let cfg = EngineConfig {
        include_roots: vec![dir.path().to_path_buf()],
        max_include_bytes: 16,
        ..EngineConfig::default()
    };
    let engine = PromptRenderEngine::new(cfg);
    let template = format!("__INCLUDE({})__", path.display());
    let result = engine
        .render(&template, &RenderVars::new(), &NullValueLoader)
        .await
        .unwrap();
    assert_eq!(result.rendered.len(), 16);
    assert_eq!(result.stats.content_loaded, 1);
}

#[tokio::test]
async fn include_recursion_depth_limit() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("loop.txt");
    std::fs::write(&path, format!("__INCLUDE({})__", path.display())).unwrap();
    let cfg = EngineConfig {
        include_roots: vec![dir.path().to_path_buf()],
        max_recursion_depth: 2,
        ..EngineConfig::default()
    };
    let engine = PromptRenderEngine::new(cfg);
    let template = format!("__INCLUDE({})__", path.display());
    let result = engine
        .render(&template, &RenderVars::new(), &NullValueLoader)
        .await
        .unwrap();
    // Recursion eventually trips the depth gate; the failing include is
    // converted to a soft marker per the "失败可恢复" design rule.
    assert!(result.stats.content_failed >= 1);
    assert!(result.rendered.contains("recursion depth exceeded"));
}

#[tokio::test]
async fn exec_disabled_by_default() {
    let engine = PromptRenderEngine::with_defaults();
    let result = engine
        .render("[__EXEC(echo hi)__]", &RenderVars::new(), &NullValueLoader)
        .await
        .unwrap();
    assert_eq!(result.stats.exec_failed, 1);
    assert!(result.rendered.contains("disabled by config"));
}

#[derive(Debug)]
struct TestExecutor;
#[async_trait]
impl PromptExec for TestExecutor {
    async fn exec(&self, req: PromptExecRequest) -> Result<PromptExecOutput, String> {
        Ok(PromptExecOutput {
            exit_code: 0,
            stdout: if req.command == "printf hi" {
                "hi".into()
            } else {
                String::new()
            },
            stderr: String::new(),
            timed_out: req.command == "sleep 1",
        })
    }
}

#[tokio::test]
async fn exec_requires_injected_executor() {
    let engine = PromptRenderEngine::new(EngineConfig {
        allow_exec: true,
        ..Default::default()
    });
    assert!(engine
        .render("__EXEC(echo hi)__", &RenderVars::new(), &NullValueLoader)
        .await
        .unwrap_err()
        .to_string()
        .contains("without an executor"));
}

#[tokio::test]
async fn exec_runs_when_enabled() {
    let cfg = EngineConfig {
        allow_exec: true,
        executor: Some(Arc::new(TestExecutor)),
        ..EngineConfig::default()
    };
    let engine = PromptRenderEngine::new(cfg);
    let result = engine
        .render(
            "v=__EXEC(printf hi)__!",
            &RenderVars::new(),
            &NullValueLoader,
        )
        .await
        .unwrap();
    assert_eq!(result.rendered, "v=hi!");
    assert_eq!(result.stats.exec_run, 1);
}

#[tokio::test]
async fn exec_timeout_failure_counted() {
    let cfg = EngineConfig {
        allow_exec: true,
        exec_timeout: Duration::from_millis(50),
        executor: Some(Arc::new(TestExecutor)),
        ..EngineConfig::default()
    };
    let engine = PromptRenderEngine::new(cfg);
    let result = engine
        .render("v=__EXEC(sleep 1)__", &RenderVars::new(), &NullValueLoader)
        .await
        .unwrap();
    assert_eq!(result.stats.exec_failed, 1);
    assert!(result.rendered.contains("timed out"));
}

#[tokio::test]
async fn nested_include_directive_runs_var() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("inc.txt");
    std::fs::write(&path, "name=__ENV($name)__").unwrap();
    let cfg = EngineConfig {
        include_roots: vec![dir.path().to_path_buf()],
        ..EngineConfig::default()
    };
    let engine = PromptRenderEngine::new(cfg);
    let mut vars = RenderVars::new();
    vars.env.insert("name".into(), Json::String("ada".into()));
    let template = format!("[__INCLUDE({})__]", path.display());
    let result = engine
        .render(&template, &vars, &NullValueLoader)
        .await
        .unwrap();
    assert_eq!(result.rendered, "[name=ada]");
}

#[tokio::test]
async fn truncated_when_over_total_cap() {
    let cfg = EngineConfig {
        max_total_bytes: 4,
        ..EngineConfig::default()
    };
    let engine = PromptRenderEngine::new(cfg);
    let result = engine
        .render("abcdefghij", &RenderVars::new(), &NullValueLoader)
        .await
        .unwrap();
    assert_eq!(result.rendered.len(), 4);
    assert!(result.truncated);
}

#[test]
fn dotted_path_resolves_against_object() {
    let mut map = HashMap::new();
    map.insert("owner".into(), json!({ "name": "x" }));
    let v = resolve_dotted_path(&map, "owner.name").unwrap();
    assert_eq!(v, &Json::String("x".into()));
}
