use super::*;
use ::kRPC::RPCContext;
use buckyos_api::{AiRole, AiccHandler, CancelResponse, LlmChatInvokeResponse};
use llm_context::deps::LlmInferenceRequest;
use std::sync::Mutex as StdMutex;

struct RecordingAicc {
    calls: Arc<StdMutex<Vec<(&'static str, Value)>>>,
    response: LlmChatInvokeResponse,
    route: Option<buckyos_api::RouteResolveResponse>,
}

#[async_trait]
impl AiccHandler for RecordingAicc {
    async fn handle_cancel(
        &self,
        _task_id: &str,
        _ctx: RPCContext,
    ) -> Result<CancelResponse, RPCErrors> {
        panic!("unexpected cancellation")
    }

    async fn handle_route_resolve(
        &self,
        request: RouteResolveRequest,
        _ctx: RPCContext,
    ) -> Result<buckyos_api::RouteResolveResponse, RPCErrors> {
        self.calls.lock().unwrap().push((
            ai_methods::ROUTE_RESOLVE,
            serde_json::to_value(request).unwrap(),
        ));
        self.route
            .clone()
            .ok_or_else(|| RPCErrors::UnknownMethod(ai_methods::ROUTE_RESOLVE.into()))
    }

    async fn handle_chat_completions_create(
        &self,
        request: LlmChatInvokeRequest,
        _ctx: RPCContext,
    ) -> Result<LlmChatInvokeResponse, RPCErrors> {
        self.calls.lock().unwrap().push((
            ai_methods::CHAT_COMPLETIONS_CREATE,
            serde_json::to_value(request).unwrap(),
        ));
        Ok(self.response.clone())
    }

    async fn handle_helper_llm_chat(
        &self,
        request: LlmChatHelperRequest,
        _ctx: RPCContext,
    ) -> Result<LlmChatInvokeResponse, RPCErrors> {
        self.calls.lock().unwrap().push((
            ai_methods::HELPER_LLM_CHAT,
            serde_json::to_value(request).unwrap(),
        ));
        Ok(self.response.clone())
    }
}

fn aicc_inference_request(model: &str) -> LlmInferenceRequest {
    LlmInferenceRequest {
        trace_id: Some("xllm-trace".into()),
        messages: vec![AiMessage::text(AiRole::User, "hello")],
        model_alias: model.into(),
        fallbacks: vec!["llm.fallback".into()],
        temperature: Some(0.5),
        max_completion_tokens: Some(1234),
        force_json: true,
        json_schema: Some(json!({"type": "object"})),
        provider_options: None,
        disable_capabilities: vec!["web_search".into()],
        tool_specs: vec![ToolSpecLite {
            name: "read_file".into(),
            description: "Read a file".into(),
            args_schema: json!({"type": "object"}),
        }],
        allow_tool_calls: true,
        route_group: None,
        abort: llm_context::interrupt::InferenceAbortToken::noop(),
    }
}

fn aicc_success_response() -> LlmChatInvokeResponse {
    serde_json::from_value(json!({
        "task_id": "aicc-task",
        "status": "succeeded",
        "message": AiMessage::text(AiRole::Assistant, "done"),
        "usage": {"input_tokens": 4, "output_tokens": 2, "total_tokens": 6},
        "cost": {"amount": 0.01, "currency": "USD"},
        "finish_reason": "stop",
        "provider_task_ref": "provider-task"
    }))
    .unwrap()
}

#[tokio::test]
async fn aicc_token_override_does_not_replace_the_runtime_token_pair() {
    let mut runtime = buckyos_api::BuckyOSRuntime::new(
        "app2", Some("alice".into()), BuckyOSRuntimeType::AppClient,
    );
    runtime.zone_id = name_lib::DID::new("web", "test.invalid");
    let session = json!({ "iss": "verify-hub", "exp": u64::MAX }).to_string();
    *runtime.session_token.write().await = session.clone();
    *runtime.refresh_token.write().await = "rotated-refresh-token".into();
    let llm = AiccLlmClient::with_session_token(Some("provider-only-token".into()));
    llm.client(&runtime).await.unwrap();
    assert_eq!(*runtime.session_token.read().await, session);
    assert_eq!(*runtime.refresh_token.read().await, "rotated-refresh-token");
    AiccLlmClient::new().client(&runtime).await.unwrap();
    assert_eq!(*runtime.session_token.read().await, session);
    assert_eq!(*runtime.refresh_token.read().await, "rotated-refresh-token");
}

#[tokio::test]
async fn aicc_model_selectors_preserve_inference_contract() {
    for (model, method, model_field) in [
        ("llm.chat", ai_methods::HELPER_LLM_CHAT, "logical_model"),
        (
            "gpt-5.6-sol@openai-main",
            ai_methods::CHAT_COMPLETIONS_CREATE,
            "exact_model",
        ),
        (
            "gpt-5.6-sol:reasoning-medium@openai-main",
            ai_methods::CHAT_COMPLETIONS_CREATE,
            "exact_model",
        ),
    ] {
        for mode in ["text", "any_json", "json_schema"] {
            let calls = Arc::new(StdMutex::new(Vec::new()));
            let response = aicc_success_response();
            let client = AiccClient::new_in_process(Box::new(RecordingAicc {
                calls: calls.clone(),
                response: response.clone(),
                route: None,
            }));
            let mut request = aicc_inference_request(model);
            request.allow_tool_calls = mode == "json_schema";
            request.force_json = mode != "text";
            request.route_group = Some("grp-1".into());
            if mode == "any_json" {
                request.json_schema = None;
            }
            let result = AiccLlmClient::infer_with_client(&client, request)
                .await
                .unwrap();
            assert_eq!(result.route_trace, None);
            let result = result.response;
            assert_eq!(result.message, response.message.unwrap());
            assert_eq!(result.usage, response.usage);
            assert_eq!(result.cost, response.cost);
            assert_eq!(result.finish_reason, response.finish_reason);
            assert_eq!(result.provider_task_ref, response.provider_task_ref);

            let calls = calls.lock().unwrap();
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0].0, method);
            let mut expected = json!({
                "trace_id": "xllm-trace",
                "execution_mode": "immediate",
                "messages": [AiMessage::text(AiRole::User, "hello")],
                "temperature": 0.5,
                "max_output_tokens": 1234
            });
            expected[model_field] = json!(model);
            if mode == "json_schema" {
                expected["tools"] = json!([{
                    "type": "function", "name": "read_file", "description": "Read a file",
                    "args_json_schema": {"type": "object"}
                }]);
                expected["response_format"] = json!({
                    "type": "json_schema",
                    "json_schema": {"name": "llm_response", "schema": {"type": "object"}}
                });
            } else if mode == "any_json" {
                expected["response_format"] = json!({
                    "type": "json_schema",
                    "json_schema": {
                        "name": "llm_response",
                        "schema": {"type": "object", "additionalProperties": true},
                        "strict": false
                    }
                });
            }
            if model_field == "logical_model" {
                // Only a logical request is routed by a group.
                expected["route_group"] = json!("grp-1");
                expected["requirements"] = json!({});
                if mode == "json_schema" {
                    expected["requirements"]["tool_call"] = json!(true);
                }
                if mode != "text" {
                    expected["requirements"]["json_schema"] = json!(true);
                }
                expected["disable"] = json!({"web_search": true});
            }
            assert_eq!(calls[0].1, expected);
        }
    }
}

fn web_search_request(model: &str) -> LlmInferenceRequest {
    let mut request = aicc_inference_request(model);
    request.disable_capabilities = Vec::new();
    request.provider_options = Some(json!({"web_search": true}));
    request.route_group = Some("grp-1".into());
    request
}

fn resolved_route(enabled: &[&str], disabled: &[&str]) -> buckyos_api::RouteResolveResponse {
    serde_json::from_value(json!({
        "selected_exact_model": "gpt-5.6@sn",
        "selected_model_uid": "uid",
        "provider_instance_name": "sn",
        "provider_profile_id": "sn",
        "protocol_adapter_id": "openai-responses",
        "model_driver_id": "openai",
        "origin_model_id": "gpt-5.6",
        "provider_model_id": "gpt-5.6",
        "operation": "responses.create",
        "enabled_capabilities": enabled,
        "disabled_capabilities": disabled,
        "inventory_revision": "1"
    }))
    .unwrap()
}

/// `--web-search` asks the model the route already uses: AICC resolves
/// the request as it is, and a model that cannot search fails the call
/// instead of AICC routing to one that can.
#[tokio::test]
async fn aicc_web_search_asks_the_routed_model_and_never_another() {
    for (enabled, disabled) in [
        (&["tool_call", "web_search"][..], &[][..]),
        (&["tool_call"][..], &[][..]),
        (&["tool_call"][..], &["web_search"][..]),
    ] {
        let calls = Arc::new(StdMutex::new(Vec::new()));
        let client = AiccClient::new_in_process(Box::new(RecordingAicc {
            calls: calls.clone(),
            response: aicc_success_response(),
            route: Some(resolved_route(enabled, disabled)),
        }));
        let result =
            AiccLlmClient::infer_with_client(&client, web_search_request("llm.chat")).await;
        let calls = calls.lock().unwrap();
        assert_eq!(calls[0].0, ai_methods::ROUTE_RESOLVE);
        assert_eq!(calls[0].1["logical_model"], "llm.chat");
        assert_eq!(calls[0].1["route_group"], "grp-1");
        assert_eq!(
            calls[0].1["requirements"],
            json!({"tool_call": true, "json_schema": true}),
            "resolved as the call would be without web search"
        );
        if enabled.contains(&"web_search") {
            result.unwrap();
            assert_eq!(calls.len(), 2);
            assert_eq!(calls[1].0, ai_methods::HELPER_LLM_CHAT);
            assert_eq!(
                calls[1].1["requirements"],
                json!({"tool_call": true, "json_schema": true, "web_search": true})
            );
            assert!(calls[1].1.get("disable").is_none());
        } else {
            let error = result.unwrap_err();
            assert!(
                matches!(
                    &error,
                    LLMComputeError::Provider {
                        failure: ProviderFailure::Refused { code },
                        ..
                    } if code == REFUSED_UNSUPPORTED_OPERATION
                ),
                "{error:?}"
            );
            let text = error.to_string();
            assert!(text.contains("web search unavailable"), "{text}");
            assert!(text.contains("`llm.chat` uses `gpt-5.6@sn`"), "{text}");
            assert_eq!(text.contains("turned off on `llm.chat`"), !disabled.is_empty(), "{text}");
            assert_eq!(calls.len(), 1, "no inference without web search");
        }
    }
}

#[tokio::test]
async fn aicc_web_search_on_an_exact_model_is_its_own_requirement() {
    let calls = Arc::new(StdMutex::new(Vec::new()));
    let client = AiccClient::new_in_process(Box::new(RecordingAicc {
        calls: calls.clone(),
        response: aicc_success_response(),
        route: None,
    }));
    AiccLlmClient::infer_with_client(&client, web_search_request("gpt-5.6-sol@openai-main"))
        .await
        .unwrap();
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1, "an exact model is not resolved");
    assert_eq!(calls[0].0, ai_methods::CHAT_COMPLETIONS_CREATE);
    assert_eq!(calls[0].1["web_search"], true);
    drop(calls);

    let mut response = aicc_success_response();
    response.status = AiMethodStatus::Failed;
    let client = AiccClient::new_in_process(Box::new(RecordingAicc {
        calls: Arc::new(StdMutex::new(Vec::new())),
        response,
        route: None,
    }));
    let error =
        AiccLlmClient::infer_with_client(&client, web_search_request("gpt-5.6-sol@openai-main"))
            .await
            .unwrap_err();
    assert!(
        error.to_string().contains("chat.completions.create with web search failed"),
        "{error}"
    );
}

#[tokio::test]
async fn aicc_route_trace_reaches_the_caller() {
    let mut response = aicc_success_response();
    response.route_trace = Some(serde_json::from_value(json!({
        "attempts": [],
        "final_model": "qwen3-8b@local",
        "fallback": {"kind": "coverage", "from": "llm.plan", "to": "llm.fallback"}
    })).unwrap());
    let client = AiccClient::new_in_process(Box::new(RecordingAicc {
        calls: Arc::new(StdMutex::new(Vec::new())),
        response,
        route: None,
    }));
    let result = AiccLlmClient::infer_with_client(&client, aicc_inference_request("llm.plan"))
        .await
        .unwrap();
    let trace = result.route_trace.unwrap();
    let fallback = trace.fallback.unwrap();
    assert_eq!(fallback.kind, buckyos_api::RouteFallbackKind::Coverage);
    assert_eq!(fallback.from, "llm.plan");
    assert_eq!(result.response.extra, Some(json!({"model": "qwen3-8b@local"})));
}

#[tokio::test]
async fn aicc_invalid_exact_selectors_never_reach_routing() {
    let calls = Arc::new(StdMutex::new(Vec::new()));
    let client = AiccClient::new_in_process(Box::new(RecordingAicc {
        calls: calls.clone(),
        response: aicc_success_response(),
        route: None,
    }));
    for model in ["@provider", "model@", "model@provider@other"] {
        let error = AiccLlmClient::infer_with_client(&client, aicc_inference_request(model))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("chat.completions.create"));
        assert!(error.to_string().contains("exact_model"));
    }
    assert!(calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn aicc_unsuccessful_calls_report_selected_method_without_fallback() {
    for (model, method) in [
        ("llm.chat", ai_methods::HELPER_LLM_CHAT),
        (
            "gpt-5.6-sol@openai-main",
            ai_methods::CHAT_COMPLETIONS_CREATE,
        ),
    ] {
        for status in [
            AiMethodStatus::Succeeded,
            AiMethodStatus::Failed,
            AiMethodStatus::Running,
        ] {
            let calls = Arc::new(StdMutex::new(Vec::new()));
            let mut response = aicc_success_response();
            response.status = status;
            response.message = None;
            let client = AiccClient::new_in_process(Box::new(RecordingAicc {
                calls: calls.clone(),
                response,
                route: None,
            }));
            let error =
                AiccLlmClient::infer_with_client(&client, aicc_inference_request(model))
                    .await
                    .unwrap_err();
            assert!(error.to_string().contains(method));
            assert_eq!(calls.lock().unwrap().len(), 1);
        }
    }
}

/// 记录每次推理请求的关键信息。
#[derive(Clone, Debug)]
struct SeenRequest {
    model: String,
    messages: Vec<AiMessage>,
    tool_names: Vec<String>,
    tool_specs: Vec<ToolSpecLite>,
    allow_tool_calls: bool,
    force_json: bool,
    provider_options: Option<Value>,
}

struct ScriptedLlm {
    script: StdMutex<Vec<Result<AiResponse, LLMComputeError>>>,
    seen: StdMutex<Vec<SeenRequest>>,
}

impl ScriptedLlm {
    fn new(items: Vec<Result<AiResponse, LLMComputeError>>) -> Arc<Self> {
        Arc::new(Self {
            script: StdMutex::new(items.into_iter().rev().collect()),
            seen: StdMutex::new(Vec::new()),
        })
    }

    fn seen(&self) -> Vec<SeenRequest> {
        self.seen.lock().unwrap().clone()
    }

    fn calls(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

#[async_trait]
impl LlmClient for ScriptedLlm {
    async fn infer(&self, req: LlmInferenceRequest) -> Result<AiResponse, LLMComputeError> {
        self.seen.lock().unwrap().push(SeenRequest {
            model: req.model_alias.clone(),
            messages: req.messages.clone(),
            tool_names: req.tool_specs.iter().map(|t| t.name.clone()).collect(),
            tool_specs: req.tool_specs.clone(),
            allow_tool_calls: req.allow_tool_calls,
            force_json: req.force_json,
            provider_options: req.provider_options.clone(),
        });
        match self.script.lock().unwrap().pop() {
            Some(r) => r,
            None => Err(LLMComputeError::Internal("script exhausted".into())),
        }
    }
}

fn text(s: &str) -> Result<AiResponse, LLMComputeError> {
    Ok(AiResponse::text(s))
}

struct ExternalTasks;

#[async_trait]
impl RunningTaskResolver for ExternalTasks {
    async fn state(&self, task_id: &str) -> crate::task_model::TaskState {
        assert_eq!(task_id, "bucky:42");
        crate::task_model::TaskState::Finished(crate::task_model::TaskResult {
            success: true,
            output: "external task completed".into(),
            tool_result: None,
        })
    }

    async fn wait(&self, task_id: &str, _: Option<u64>) -> crate::task_model::TaskState {
        self.state(task_id).await
    }

    async fn cancel(
        &self,
        task_id: &str,
    ) -> Result<crate::task_model::TaskState, crate::task_model::CancelUnsupported> {
        Ok(self.state(task_id).await)
    }

    async fn active(&self) -> Vec<crate::task_model::TaskBrief> {
        Vec::new()
    }
}

#[tokio::test]
async fn runtime_preserves_host_task_resolver() {
    let env = Env::new();
    let mut deps = env.deps(ScriptedLlm::new(vec![]));
    deps.buckyos_tasks = Some(Arc::new(ExternalTasks));
    let prepared = XllmTask::prepare(
        &env.workdir,
        TaskInput::question("q"),
        TaskOverrides {
            tools: Some(true),
            ..env.overrides()
        },
        &deps,
    )
    .await
    .unwrap();
    assert!(prepared.manager.resolver().can_resolve("bucky:42"));
    for name in [
        crate::tasks::TOOL_GET_TASK_STATE,
        crate::tasks::TOOL_WAIT_TASK,
        crate::tasks::TOOL_CANCEL_TASK,
    ] {
        let obs = prepared
            .manager
            .call_tool(
                AiToolCall {
                    name: name.into(),
                    call_id: name.into(),
                    args: HashMap::from([("task_id".into(), json!("bucky:42"))]),
                },
                ToolCallCtx::noop(),
            )
            .await
            .unwrap();
        assert!(
            format!("{obs:?}").contains("external task completed"),
            "{obs:?}"
        );
    }
}

fn tool_call(name: &str, args: Value, id: &str) -> Result<AiResponse, LLMComputeError> {
    let args: HashMap<String, Value> = args
        .as_object()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .collect();
    Ok(AiResponse::from_parts(
        None,
        vec![AiToolCall {
            name: name.into(),
            args,
            call_id: id.into(),
        }],
        vec![],
    ))
}

struct Env {
    tmp: tempfile::TempDir,
    workdir: PathBuf,
    runs_dir: PathBuf,
}

impl Env {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let workdir = tmp.path().join("project").join("src");
        std::fs::create_dir_all(&workdir).unwrap();
        let runs_dir = tmp.path().join("runs");
        Self {
            tmp,
            workdir,
            runs_dir,
        }
    }

    fn project(&self) -> PathBuf {
        self.tmp.path().join("project")
    }

    fn write(&self, rel: &str, content: &str) {
        let p = self.tmp.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }

    fn deps(&self, llm: Arc<ScriptedLlm>) -> XllmDeps {
        XllmDeps::default()
            .with_llm(llm)
            .with_lock_dir(self.tmp.path().join("locks"))
    }

    fn overrides(&self) -> TaskOverrides {
        TaskOverrides {
            runs_dir: Some(self.runs_dir.clone()),
            ..Default::default()
        }
    }

    fn store(&self) -> RunStore {
        RunStore::disk(self.runs_dir.clone())
    }

    async fn run(
        &self,
        input: TaskInput,
        overrides: TaskOverrides,
        llm: Arc<ScriptedLlm>,
    ) -> Result<RunOutcome, XllmError> {
        let deps = self.deps(llm);
        let prepared = XllmTask::prepare(&self.workdir, input, overrides, &deps).await?;
        let mut run = XllmRun::start(prepared, deps).await?;
        run.execute().await
    }
}

fn system_text(req: &SeenRequest) -> String {
    req.messages
        .iter()
        .find(|m| m.role == AiRole::System)
        .map(|m| m.text_content())
        .unwrap_or_default()
}

fn user_text(req: &SeenRequest) -> String {
    req.messages
        .iter()
        .filter(|m| m.role == AiRole::User)
        .map(|m| m.text_content())
        .collect::<Vec<_>>()
        .join("\n")
}

fn pos(hay: &str, needle: &str) -> usize {
    hay.find(needle)
        .unwrap_or_else(|| panic!("`{needle}` not found in:\n{hay}"))
}

const PARENT_CONFIG: &str = r#"
model: llm.chat
max_tool_iterations: 3
prompt:
  select: review
  groups:
    checkpr: "./checkpr.yaml"
    review:
      default_user: |
        Review the code in {{runtime.cwd}}.
      sections:
        role:
          text: You are a code reviewer.
        contexts:
          text: "Project: {{env.XLLM_TEST_PROJECT}}. Cwd: {{runtime.cwd}}."
        rules:
          text: Read before judging.
        cmd_manual:
          text: Prefer rg.
        output_format:
          text: Answer in the report field.
      tools:
        enabled: true
        bash_tools:
          - name: rg
            description: search
            command: rg
            usage: "rg -n <pattern>"
    docs:
      sections:
        role:
          text: You are a docs editor.
  sections:
    "50":
      name: delivery_checklist
      text: Check references.
"#;

const CHILD_CONFIG: &str = r#"
prompt:
  select: review
  sections:
    rules:
      text: Only report grounded findings.
    "25":
      name: project_conventions
      text: Public API changes need caller checks.
    "50":
      text: ""
    "100":
      text: Report file, evidence, suggestion.
"#;

const CHECKPR_GROUP: &str = r#"
default_user: Check the git diff.
sections:
  role:
    text: You are a change reviewer.
tools:
  enabled: false
"#;

#[test]
fn discovery_walks_up_and_orders_ancestor_first() {
    let env = Env::new();
    env.write("project/.llm_context", "model: a\n");
    env.write("project/src/.llm_context", "model: b\n");
    let found = discover_config_files(&env.workdir);
    assert_eq!(found.len(), 2);
    assert!(found[0].starts_with(env.project()));
    assert!(found[1].starts_with(&env.workdir));
    let merged = merge_config_layers(&load_config_layers(&env.workdir).unwrap()).unwrap();
    assert_eq!(merged.model.as_deref(), Some("b"));
    assert_eq!(merged.files.len(), 2);
}

#[test]
fn section_key_errors_are_diagnosable() {
    let path = Path::new("/tmp/x/.llm_context");
    let err =
        parse_llm_context_file(path, "prompt:\n  sections:\n    rules: a\n    \"30\": b\n")
            .unwrap_err();
    assert!(err.to_string().contains("line 30"), "{err}");
    let err = parse_llm_context_file(path, "prompt:\n  sections:\n    bogus: a\n").unwrap_err();
    assert!(err.to_string().contains("unknown section alias"), "{err}");
    let err = parse_llm_context_file(
        path,
        "prompt:\n  sections:\n    \"25\":\n      name: rules\n      text: x\n",
    )
    .unwrap_err();
    assert!(err.to_string().contains("bound to line 30"), "{err}");
    let err = parse_llm_context_file(path, "prompt:\n  sections:\n    \"0\": a\n").unwrap_err();
    assert!(err.to_string().contains("positive"), "{err}");
    let err = parse_llm_context_file(path, "unknown_field: 1\n").unwrap_err();
    assert!(err.to_string().contains("unknown field"), "{err}");
    let err = parse_llm_context_file(
        path,
        "prompt:\n  mode: custom\n  system: x\n  select: review\n",
    )
    .unwrap_err();
    assert!(err.to_string().contains("custom"), "{err}");
    let err = parse_llm_context_file(
        path,
        "tools:\n  tools:\n    - groupname: bash\n      mcp: x\n",
    )
    .unwrap_err();
    assert!(err.to_string().contains("exactly one"), "{err}");
    assert_eq!(
        parse_llm_context_file(path, "runs_dir: none\n")
            .unwrap()
            .runs_dir,
        Some(RunsDirSetting::Disabled)
    );
}

#[tokio::test]
async fn sections_assemble_by_line_with_inheritance_and_clearing() {
    let env = Env::new();
    env.write("project/.llm_context", PARENT_CONFIG);
    env.write("project/src/.llm_context", CHILD_CONFIG);
    env.write("project/checkpr.yaml", CHECKPR_GROUP);
    std::env::set_var("XLLM_TEST_PROJECT", "demo");
    let llm = ScriptedLlm::new(vec![text("fine")]);
    let outcome = env
        .run(TaskInput::default(), env.overrides(), llm.clone())
        .await
        .unwrap();
    let record = outcome.record().clone();
    assert_eq!(record.status, RunStatus::Completed);
    assert_eq!(record.prompt.group.as_deref(), Some("review"));
    let sys = system_text(&llm.seen()[0]);
    let p_role = pos(&sys, "## role");
    let p_ctx = pos(&sys, "## contexts");
    let p_25 = pos(&sys, "## project_conventions");
    let p_rules = pos(&sys, "## rules");
    let p_cmd = pos(&sys, "## cmd_manual");
    let p_out = pos(&sys, "## output_format");
    let p_proto = pos(&sys, "## runtime_protocol");
    assert!(
        p_role < p_ctx
            && p_ctx < p_25
            && p_25 < p_rules
            && p_rules < p_cmd
            && p_cmd < p_out
            && p_out < p_proto
    );
    assert!(
        !sys.contains("delivery_checklist"),
        "cleared section must vanish"
    );
    assert!(!sys.contains("Check references"));
    assert!(sys.contains("Only report grounded findings"));
    assert!(
        !sys.contains("Read before judging"),
        "child replaces parent text"
    );
    assert!(sys.contains("Report file, evidence, suggestion"));
    assert!(
        !sys.contains("Answer in the report field"),
        "100 == output_format"
    );
    assert!(sys.contains("Project: demo."));
    assert!(sys.contains(&format!("Cwd: {}", record.workdir)));
    // contexts 的 cwd 已由模板呈现，系统不重复追加；时间仍追加。
    assert!(!sys.contains("Working directory:"));
    assert!(sys.contains("Current time:"));
    // exec 启用：命令手册出现；rules 列出工具。
    assert!(sys.contains("rg -n <pattern>"));
    assert!(sys.contains("Native tools available"));
    assert!(sys.contains(TOOL_SHELL));
    // 组默认任务进入 user。
    let user = user_text(&llm.seen()[0]);
    assert!(user.contains(&format!("Review the code in {}", record.workdir)));
    assert_eq!(record.input.request_source, "group_default");
    assert_eq!(record.config.limits.max_tool_iterations, 3);
    assert!(record
        .prompt
        .template_vars
        .contains_key("env.XLLM_TEST_PROJECT"));
    assert!(record.config.tools.enabled);
    assert_eq!(record.config.tools.native.len(), 7);
}

#[tokio::test]
async fn web_search_reaches_the_provider_and_the_prompt() {
    let env = Env::new();
    let llm = ScriptedLlm::new(vec![text("ok"), text("ok")]);
    let rec = env
        .run(
            TaskInput::question("q"),
            TaskOverrides {
                web_search: true,
                ..env.overrides()
            },
            llm.clone(),
        )
        .await
        .unwrap()
        .record()
        .clone();
    assert!(rec.config.web_search);
    assert_eq!(rec.config.sources.get("web_search").map(String::as_str), Some("cli"));
    assert_eq!(llm.seen()[0].provider_options, Some(json!({"web_search": true})));
    assert!(system_text(&llm.seen()[0]).contains(WEB_SEARCH_CAPABILITY));
    // A custom system prompt keeps the capabilities line.
    let rec = env
        .run(
            TaskInput::question("q"),
            TaskOverrides {
                web_search: true,
                system: Some("Answer briefly.".into()),
                ..env.overrides()
            },
            llm.clone(),
        )
        .await
        .unwrap()
        .record()
        .clone();
    assert!(rec.config.web_search);
    assert!(system_text(&llm.seen()[1]).contains(WEB_SEARCH_CAPABILITY));

    let off = ScriptedLlm::new(vec![text("ok")]);
    env.run(TaskInput::question("q"), env.overrides(), off.clone())
        .await
        .unwrap();
    assert_eq!(off.seen()[0].provider_options, None);
    assert!(!system_text(&off.seen()[0]).contains(WEB_SEARCH_CAPABILITY));

    // Only AICC searches, and a run cannot both enable and disable it.
    let err = env
        .run(
            TaskInput::question("q"),
            TaskOverrides {
                web_search: true,
                provider: Some(ProviderKind::Openai),
                model: Some("gpt-test".into()),
                ..env.overrides()
            },
            ScriptedLlm::new(vec![]),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, XllmError::Capability(_)), "{err}");
    let err = env
        .run(
            TaskInput::question("q"),
            TaskOverrides {
                web_search: true,
                disable_capabilities: vec!["web_search".into()],
                ..env.overrides()
            },
            ScriptedLlm::new(vec![]),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, XllmError::Input(_)), "{err}");
}

#[tokio::test]
async fn select_switches_group_and_external_group_is_expanded() {
    let env = Env::new();
    env.write("project/.llm_context", PARENT_CONFIG);
    env.write("project/src/.llm_context", CHILD_CONFIG);
    env.write("project/checkpr.yaml", CHECKPR_GROUP);
    std::env::set_var("XLLM_TEST_PROJECT", "demo");
    let llm = ScriptedLlm::new(vec![text("ok")]);
    let overrides = TaskOverrides {
        select: Some("checkpr".into()),
        ..env.overrides()
    };
    let outcome = env
        .run(TaskInput::default(), overrides, llm.clone())
        .await
        .unwrap();
    let rec = outcome.record();
    assert_eq!(rec.prompt.group.as_deref(), Some("checkpr"));
    let sys = system_text(&llm.seen()[0]);
    assert!(sys.contains("You are a change reviewer"));
    assert!(
        !sys.contains("You are a code reviewer"),
        "no text from unselected group"
    );
    assert!(
        sys.contains("Only report grounded findings"),
        "directory-level sections still apply"
    );
    assert!(!rec.config.tools.enabled, "external group disables tools");
    assert!(sys.contains("no tools or actions can be called"));
    assert!(!sys.contains("## cmd_manual"));
    assert!(user_text(&llm.seen()[0]).contains("Check the git diff"));

    // 不存在的组
    let err = XllmTask::prepare(
        &env.workdir,
        TaskInput::default(),
        TaskOverrides {
            select: Some("nope".into()),
            ..env.overrides()
        },
        &env.deps(ScriptedLlm::new(vec![])),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("does not exist"), "{err}");
    assert!(err.to_string().contains("checkpr"), "{err}");
}

#[tokio::test]
async fn custom_system_overrides_groups_but_keeps_protocol_and_capabilities() {
    let env = Env::new();
    env.write("project/.llm_context", PARENT_CONFIG);
    env.write("project/checkpr.yaml", CHECKPR_GROUP);
    std::env::set_var("XLLM_TEST_PROJECT", "demo");
    let llm = ScriptedLlm::new(vec![text("ok")]);
    let overrides = TaskOverrides {
        system: Some("You are a log analyst in {{runtime.cwd}}.".into()),
        tools: Some(false),
        ..env.overrides()
    };
    let outcome = env
        .run(TaskInput::question("explain"), overrides, llm.clone())
        .await
        .unwrap();
    let rec = outcome.record();
    assert_eq!(rec.prompt.mode, PromptMode::Custom);
    assert!(rec.prompt.group.is_none());
    let sys = system_text(&llm.seen()[0]);
    assert!(sys.starts_with("You are a log analyst in"));
    assert!(!sys.contains("## role"));
    assert!(sys.contains("## runtime_protocol"));
    assert!(sys.contains("no tools or actions"));
    assert!(!rec.config.tools.enabled, "--no-tools beats group enabled");
}

#[tokio::test]
async fn template_errors_are_reported_before_any_model_call() {
    let env = Env::new();
    env.write(
        "project/.llm_context",
        "prompt:\n  sections:\n    role:\n      text: \"{{env.XLLM_DEFINITELY_MISSING}}\"\n",
    );
    std::env::remove_var("XLLM_DEFINITELY_MISSING");
    let llm = ScriptedLlm::new(vec![text("ok")]);
    let err = env
        .run(TaskInput::question("q"), env.overrides(), llm.clone())
        .await
        .unwrap_err();
    assert!(matches!(err, XllmError::Template { .. }), "{err}");
    assert!(err.to_string().contains("XLLM_DEFINITELY_MISSING"));
    assert_eq!(llm.calls(), 0);
    assert!(
        list_runs(&env.store(), None, 10).unwrap().is_empty(),
        "no run created"
    );

    let tenv = TemplateEnv::for_new_run(&RuntimeInfo {
        cwd: "/w".into(),
        ..Default::default()
    });
    assert_eq!(tenv.render("a \\{{b}} c", "t").unwrap(), "a {{b}} c");
    assert_eq!(tenv.render("cwd={{ runtime.cwd }}", "t").unwrap(), "cwd=/w");
    assert!(tenv.render("{{runtime.nope}}", "t").is_err());
    assert!(tenv.render("{{bad", "t").is_err());
}

#[tokio::test]
async fn tools_priority_group_then_prompt_tools_then_cli() {
    let env = Env::new();
    env.write("project/.llm_context", PARENT_CONFIG);
    env.write("project/checkpr.yaml", CHECKPR_GROUP);
    env.write(
        "project/src/.llm_context",
        "prompt:\n  select: review\n  tools:\n    tools: []\n",
    );
    std::env::set_var("XLLM_TEST_PROJECT", "demo");
    // 显式空列表：启用但没有工具。
    let llm = ScriptedLlm::new(vec![text("ok")]);
    let rec = env
        .run(TaskInput::question("q"), env.overrides(), llm.clone())
        .await
        .unwrap()
        .record()
        .clone();
    assert!(rec.config.tools.enabled);
    assert!(rec.config.tools.native.is_empty());
    assert!(!rec.config.tools.exec_enabled);
    assert_eq!(
        rec.config.tools.sources.get("tools").map(String::as_str),
        Some(rec.config.config_files[1].as_str())
    );
    assert!(!llm.seen()[0].allow_tool_calls);

    // 默认关闭：没有任何配置时不主动调用工具。
    let env2 = Env::new();
    let llm2 = ScriptedLlm::new(vec![text("ok")]);
    let rec2 = env2
        .run(TaskInput::question("q"), env2.overrides(), llm2.clone())
        .await
        .unwrap()
        .record()
        .clone();
    assert!(!rec2.config.tools.enabled);
    assert!(llm2.seen()[0].tool_names.is_empty());

    // --tools 且未配置列表 → 默认 bash 组。
    let llm3 = ScriptedLlm::new(vec![text("ok")]);
    let rec3 = env2
        .run(
            TaskInput::question("q"),
            TaskOverrides {
                tools: Some(true),
                ..env2.overrides()
            },
            llm3.clone(),
        )
        .await
        .unwrap()
        .record()
        .clone();
    let mut names = rec3.config.tools.all_names();
    names.sort();
    assert_eq!(
        names,
        vec![
            "cancel_task",
            "edit_file",
            "get_task_state",
            "read_file",
            "shell",
            "wait_task",
            "write_file"
        ]
    );
    assert_eq!(llm3.seen()[0].tool_names.len(), 7);
    assert!(llm3.seen()[0].allow_tool_calls);

    // function_call + tools2actions → 配置不匹配。
    let env3 = Env::new();
    env3.write(
        "project/.llm_context",
        "tools:\n  enabled: true\n  tools2actions: true\n",
    );
    let err = env3
        .run(
            TaskInput::question("q"),
            env3.overrides(),
            ScriptedLlm::new(vec![]),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, XllmError::Capability(_)), "{err}");
    // 未知工具组 / 未知具名工具
    let env4 = Env::new();
    env4.write(
        "project/.llm_context",
        "tools:\n  enabled: true\n  tools:\n    - groupname: nope\n",
    );
    let err = env4
        .run(
            TaskInput::question("q"),
            env4.overrides(),
            ScriptedLlm::new(vec![]),
        )
        .await
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("unknown builtin tool group `nope`"),
        "{err}"
    );
    env4.write(
        "project/.llm_context",
        "tools:\n  enabled: true\n  tools:\n    - name: sendmsg\n",
    );
    let err = env4
        .run(
            TaskInput::question("q"),
            env4.overrides(),
            ScriptedLlm::new(vec![]),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("sendmsg"), "{err}");
}

#[test]
fn action_parser_handles_dynamic_tags_and_terminal_report() {
    let tools = vec![
        ResolvedTool {
            name: TOOL_SHELL.into(),
            description: "".into(),
            args_schema: json!({"type":"object","properties":{"command":{"type":"string"}},"required":["command"]}),
            source: "t".into(),
        },
        ResolvedTool {
            name: "write_file".into(),
            description: "".into(),
            args_schema: json!({"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"}},"required":["path","content"]}),
            source: "t".into(),
        },
        ResolvedTool {
            name: "edit_file".into(),
            description: "".into(),
            args_schema: json!({"type":"object","properties":{"path":{"type":"string"},"old_string":{"type":"string"},"new_string":{"type":"string"}},"required":["path","old_string","new_string"]}),
            source: "t".into(),
        },
        ResolvedTool {
            name: "mytool".into(),
            description: "".into(),
            args_schema: json!({"type":"object","properties":{"foo":{"type":"integer"},"bar":{"type":"string"},"opts":{"type":"object"}}}),
            source: "t".into(),
        },
    ];
    let parser = XllmActionParser::new(&tools);
    let xml = r#"```xml
<response>
  <intent>plan</intent>
  <actions>
    <shell><![CDATA[ls -la && echo "<done>"]]></shell>
    <write_file path="a.txt"><![CDATA[hi
there]]></write_file>
    <edit_file path="x.rs"><old_string><![CDATA[a]]></old_string><new_string>b &amp; c</new_string></edit_file>
    <mytool foo="7" bar="x"><![CDATA[{"opts":{"k":1}}]]></mytool>
    <mytool foo="8"><opts><![CDATA[{"k":2}]]></opts></mytool>
  </actions>
</response>
```"#;
    let r = parser.parse(&AiResponse::text(xml)).unwrap();
    assert_eq!(r.do_actions.len(), 5);
    assert_eq!(r.do_actions[0].name, TOOL_SHELL);
    assert_eq!(
        r.do_actions[0].args["command"],
        json!("ls -la && echo \"<done>\"")
    );
    assert_eq!(r.do_actions[1].args["path"], json!("a.txt"));
    assert_eq!(r.do_actions[1].args["content"], json!("hi\nthere"));
    assert_eq!(r.do_actions[2].args["old_string"], json!("a"));
    assert_eq!(r.do_actions[2].args["new_string"], json!("b & c"));
    assert_eq!(r.do_actions[3].args["foo"], json!(7));
    assert_eq!(r.do_actions[3].args["opts"], json!({"k":1}));
    assert_eq!(r.do_actions[4].args["opts"], json!({"k":2}));
    assert_eq!(r.thought.as_deref(), Some("plan"));
    assert!(r.next_behavior.is_none());
    assert!(r.self_report.is_none());
    // Legacy alias: `<thinking>` still parses as the step intent.
    let legacy = parser
        .parse(&AiResponse::text(
            "<response><thinking>old</thinking><actions><shell>ls</shell></actions></response>",
        ))
        .unwrap();
    assert_eq!(legacy.thought.as_deref(), Some("old"));

    let done = parser
        .parse(&AiResponse::text(
            r#"<response><report end="true"><![CDATA[final <answer>]]></report></response>"#,
        ))
        .unwrap();
    assert!(done.do_actions.is_empty());
    assert_eq!(done.self_report.as_deref(), Some("final <answer>"));
    assert!(done.next_behavior.is_none());
    assert!(done.report_end);

    // 未知标签仍生成调用（由 ToolManager 报 not available）。
    let unk = parser
        .parse(&AiResponse::text(
            "<response><actions><nope x=\"1\"/></actions></response>",
        ))
        .unwrap();
    assert_eq!(unk.do_actions[0].name, "nope");
    assert!(parser.parse(&AiResponse::text("   ")).is_err());
}

#[test]
fn host_final_report_requires_host_recovery() {
    let mut record = RunRecord::synthetic("report-run", Path::new("/tmp"), RunStatus::Paused);
    assert!(ensure_host_report_not_pending(&record).is_ok());
    record.host = Some(HostRunInfo {
        assembled_by: "libopendan".into(),
        session_id: Some("session".into()),
        runtime_kind: None,
        runtime_id: None,
        env_check: Value::Null,
        extra: json!({"reports": [{"id": "first", "is_end": false}]}),
    });
    assert!(ensure_host_report_not_pending(&record).is_ok());
    record.host.as_mut().unwrap().extra["reports"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "final", "is_end": true}));
    assert!(matches!(
        ensure_host_report_not_pending(&record),
        Err(XllmError::NotResumable { .. })
    ));
}

#[test]
fn a_node_runtime_session_without_path_layers_recovers() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join(".runtime").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let manifest = json!({"entries": {}, "tool_plan": null});
    std::fs::write(bin.join(".manifest.json"), manifest.to_string()).unwrap();
    let mut record = RunRecord::synthetic("node-run", tmp.path(), RunStatus::Paused);
    let check = |path_prefix: Vec<PathBuf>| {
        json!({
            "runtime": record.config.runtime_descriptor,
            "env": {},
            "env_refs": [],
            "path_prefix": path_prefix,
            "bin_dir": bin,
            "bin_manifest": manifest,
        })
    };
    let host = |env_check: Value| HostRunInfo {
        assembled_by: "libopendan".into(),
        session_id: Some("session".into()),
        runtime_kind: Some("remote_node".into()),
        runtime_id: Some("host".into()),
        env_check,
        extra: Value::Null,
    };
    let open = || RuntimeOpenCtx::new(tmp.path(), "node-run", LoopModel::FunctionCall);

    record.host = Some(host(check(Vec::new())));
    let mut opened = open();
    restore_host_environment(&record, &mut opened).unwrap();
    assert!(opened.path_prefix.is_empty());

    // With PATH layers the overlay must still come first.
    let other = tmp.path().join("tools");
    std::fs::create_dir_all(&other).unwrap();
    record.host = Some(host(check(vec![other.clone(), bin.clone()])));
    assert!(matches!(
        restore_host_environment(&record, &mut open()),
        Err(XllmError::RecoveryBlocked(_))
    ));
    record.host = Some(host(check(vec![bin.clone(), other])));
    restore_host_environment(&record, &mut open()).unwrap();

    // A program entry is held to its recorded length and mtime.
    std::fs::write(bin.join("agent-session.exe"), b"program").unwrap();
    let stamp = session_program_stamp(&bin.join("agent-session.exe")).unwrap();
    let manifest = json!({"entries": {}, "programs": {"agent-session.exe": stamp}, "tool_plan": null});
    std::fs::write(bin.join(".manifest.json"), manifest.to_string()).unwrap();
    let mut env_check = check(Vec::new());
    env_check["bin_manifest"] = recorded_session_bin(manifest.clone());
    assert_eq!(env_check["bin_manifest"]["programs"], json!(["agent-session.exe"]));
    record.host = Some(host(env_check.clone()));
    restore_host_environment(&record, &mut open()).unwrap();
    std::fs::write(bin.join("agent-session.exe"), b"another program").unwrap();
    assert!(matches!(
        restore_host_environment(&record, &mut open()),
        Err(XllmError::RecoveryBlocked(_))
    ));

    // Another build was installed and prepared the overlay again: the run goes
    // on with its program under the same name.
    let stamp = session_program_stamp(&bin.join("agent-session.exe")).unwrap();
    let upgraded = json!({"entries": {}, "programs": {"agent-session.exe": stamp}, "tool_plan": null});
    std::fs::write(bin.join(".manifest.json"), upgraded.to_string()).unwrap();
    restore_host_environment(&record, &mut open()).unwrap();

    // ver0 recorded the stamps: node_updater converts such a run, it is not
    // read here.
    let mut ver0 = env_check;
    ver0["bin_manifest"] = upgraded;
    let mut old = record.clone();
    old.host = Some(host(ver0));
    assert!(matches!(
        restore_host_environment(&old, &mut open()),
        Err(XllmError::RecoveryBlocked(_))
    ));

    // A command the run had is gone: it cannot go on.
    let without = json!({"entries": {}, "programs": {}, "tool_plan": null});
    std::fs::write(bin.join(".manifest.json"), without.to_string()).unwrap();
    assert!(matches!(
        restore_host_environment(&record, &mut open()),
        Err(XllmError::RecoveryBlocked(_))
    ));
}

#[tokio::test]
async fn hosted_sections_can_be_disabled() {
    let env = Env::new();
    let cfg = json!({"tools": {"enabled": true}});
    for bits in 0..8u8 {
        let sections = HostPromptSections {
            capabilities: bits & 1 != 0,
            cmd_manual: bits & 2 != 0,
            runtime_protocol: bits & 4 != 0,
        };
        let mut deps = env.deps(ScriptedLlm::new(vec![]));
        deps.host_prompt_sections = sections;
        let hosted =
            XllmTask::prepare_hosted(&env.workdir, &cfg, "session.json", "HOST TEXT", &deps)
                .await
                .unwrap();
        let system = &hosted.prompt.system_prompt;
        assert!(system.starts_with("HOST TEXT"), "{system}");
        assert_eq!(system.contains("## capabilities"), sections.capabilities, "{system}");
        assert_eq!(system.contains("## cmd_manual"), sections.cmd_manual, "{system}");
        assert_eq!(
            system.contains("## runtime_protocol"),
            sections.runtime_protocol,
            "{system}"
        );
        // Recorded for diagnosis either way.
        assert!(!hosted.prompt.runtime_protocol.is_empty());
        if bits == 0 {
            assert_eq!(system, "HOST TEXT\n");
        }
    }
    // The behavior loop's reply shape lives in the runtime protocol.
    let mut deps = env.deps(ScriptedLlm::new(vec![]));
    deps.host_prompt_sections = HostPromptSections::NONE;
    let err = XllmTask::prepare_hosted(
        &env.workdir,
        &json!({"loop_model": "behavior"}),
        "session.json",
        "",
        &deps,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, XllmError::Capability(_)), "{err}");
}

#[tokio::test]
async fn a_hosted_json_schema_is_a_reply_contract() {
    let env = Env::new();
    let deps = env.deps(ScriptedLlm::new(vec![]));
    let schema = json!({"type": "object", "required": ["reply"], "properties": {"reply": {"type": "string"}}});
    let hosted = XllmTask::prepare_hosted(
        &env.workdir,
        &json!({"tools": {"enabled": true}, "json_schema": schema}),
        "session.json",
        "",
        &deps,
    )
    .await
    .unwrap();
    assert!(hosted.config.json);
    assert_eq!(hosted.config.json_schema.as_ref(), Some(&schema));
    assert!(hosted.prompt.runtime_protocol.contains("exactly one valid JSON value"));
    let req = hosted.build_request(
        json!({"kind": "one_shot", "id": "t"}),
        "trace",
        "objective",
        "",
        Vec::new(),
    );
    assert_eq!(
        req.output,
        OutputSpec::Json {
            schema: Some(schema),
            strict: true,
            max_repairs: Some(1)
        }
    );
    // A plain hosted run stays text; a behavior loop cannot take JSON.
    let plain = XllmTask::prepare_hosted(&env.workdir, &json!({}), "s.json", "", &deps)
        .await
        .unwrap();
    assert!(!plain.config.json);
    assert!(XllmTask::prepare_hosted(
        &env.workdir,
        &json!({"loop_model": "behavior", "json": true}),
        "s.json",
        "",
        &deps
    )
    .await
    .is_err());
    // The `.llm_context` file keys are validated.
    assert!(XllmTask::prepare_hosted(
        &env.workdir,
        &json!({"json_schema": "not a schema"}),
        "s.json",
        "",
        &deps
    )
    .await
    .is_err());
}

#[tokio::test]
async fn hosted_report_placeholder_preserves_schema_and_rejects_submission() {
    let env = Env::new();
    let deps = env.deps(ScriptedLlm::new(vec![]));
    let mut record = RunRecord::synthetic("host-report", &env.workdir, RunStatus::Paused);
    let schema = json!({"type":"object", "properties":{"report":{"type":"string"}}});
    record.config.tools.native.push(ResolvedTool {
        name: "report".into(),
        description: "Submit to the Session host".into(),
        args_schema: schema.clone(),
        source: "name:report".into(),
    });
    assert!(!restore_host_report_tool(&record, &deps)
        .host_tools
        .contains_key("report"));
    record.host = Some(HostRunInfo {
        assembled_by: "libopendan".into(),
        session_id: Some("session".into()),
        runtime_kind: None,
        runtime_id: None,
        env_check: Value::Null,
        extra: Value::Null,
    });
    let restored = restore_host_report_tool(&record, &deps);
    let tool = restored.host_tools.get("report").unwrap();
    assert_eq!(tool.spec().args_schema, schema);
    let ctx = SessionRuntimeContext {
        trace_id: "test".into(),
        agent_name: "test".into(),
        behavior: "test".into(),
        tool_call_index: 0,
        wakeup_id: "test".into(),
        session_id: "session".into(),
        read_token_limit: 0,
    };
    let error = tool
        .call(&ctx, json!({"report":"final", "is_end":true}))
        .await
        .unwrap_err();
    assert!(error
        .to_string()
        .contains("requires the Session host executor"));
    assert!(record.host.as_ref().unwrap().extra.is_null());
    assert!(deps.host_tools.is_empty());
}

#[test]
fn behavior_report_end_protocol_rejects_ambiguous_decisions() {
    let parser = XllmActionParser::default();
    for xml in [
        r#"<response><report>progress</report></response>"#,
        r#"<response><report end="false">progress</report></response>"#,
        r#"<response><report end="false">progress</report><next_behavior>CHECK</next_behavior></response>"#,
        r#"<response><report>progress</report><next_behavior>WAIT_USER_MSG</next_behavior></response>"#,
    ] {
        let parsed = parser.parse(&AiResponse::text(xml)).unwrap();
        assert!(!parsed.report_end, "{xml}");
        assert_eq!(parsed.self_report.as_deref(), Some("progress"));
    }
    let parsed = parser.parse(&AiResponse::text(
        r#"<response><actions/><report end="true">final</report><artifacts>["out.txt"]</artifacts><result>{"ok":true}</result></response>"#,
    )).unwrap();
    assert!(parsed.report_end);
    assert!(parsed.next_behavior.is_none());
    assert_eq!(
        parsed.report_result,
        Some(json!({"ok": true, "artifacts": ["out.txt"]}))
    );
    assert_eq!(report_artifacts(parsed.report_result.as_ref()), vec!["out.txt"]);
    for xml in [
        r#"<response><report end="true">final</report><actions><shell>echo side-effect</shell></actions></response>"#,
        r#"<response><report end="true">final</report><next_behavior>CHECK</next_behavior></response>"#,
        r#"<response><report end="true">final</report><next_behavior>WAIT_USER_MSG</next_behavior></response>"#,
        r#"<response><report end="true"> </report></response>"#,
        r#"<response><report end="TRUE">final</report></response>"#,
        r#"<response><report end=" true ">final</report></response>"#,
        r#"<response><report end="yes">final</report></response>"#,
        r#"<response><report end="false" end="true">final</report></response>"#,
        r#"<response><report>first</report><report>second</report></response>"#,
        r#"<response><report>progress</report><next_behavior>END</next_behavior></response>"#,
        r#"<response><report>progress</report><next_behavior>done</next_behavior></response>"#,
        r#"<response><artifacts>[]</artifacts></response>"#,
        r#"<response><result>null</result></response>"#,
        r#"<response><report>progress</report><artifacts>{}</artifacts></response>"#,
        r#"<response><report>progress</report><result>invalid</result></response>"#,
        r#"<response><report>progress</report><result>1</result><result>2</result></response>"#,
    ] {
        assert!(parser.parse(&AiResponse::text(xml)).is_err(), "{xml}");
    }
    let native = AiToolCall {
        name: "shell".into(),
        args: HashMap::from([("command".into(), json!("echo side-effect"))]),
        call_id: "native-1".into(),
    };
    let conflict = AiResponse::from_parts(
        Some(r#"<response><report end="true">final</report></response>"#.into()),
        vec![native.clone()],
        vec![],
    );
    assert!(parser.parse(&conflict).is_err());
    let native_only = AiResponse::from_parts(None, vec![native], vec![]);
    assert_eq!(parser.parse(&native_only).unwrap().do_actions.len(), 1);
}

#[test]
fn action_usage_and_parser_agree_on_raw_body_values() {
    let tool = ResolvedTool {
        name: "read_file".into(),
        description: "Read a file".into(),
        args_schema: json!({
            "type": "object",
            "properties": {"path": {"type": "string", "description": "File path"}},
            "required": ["path"]
        }),
        source: "test".into(),
    };
    let parser = XllmActionParser::new(&[tool.clone()]);
    for action in [
        r#"<read_file path="fixture.txt"><![CDATA[]]></read_file>"#,
        r#"<read_file path="fixture.txt"><![CDATA[   ]]></read_file>"#,
        r#"<read_file path="fixture.txt"/>"#,
        "<read_file><![CDATA[fixture.txt]]></read_file>",
        "<read_file><path>fixture.txt</path></read_file>",
    ] {
        let response =
            AiResponse::text(format!("<response><actions>{action}</actions></response>"));
        let parsed = parser.parse(&response).unwrap();
        assert_eq!(
            parsed.do_actions[0].args["path"],
            json!("fixture.txt"),
            "{action}"
        );
    }
    let usage = render_action_usage(&tool);
    let example = usage.lines().next().unwrap().strip_prefix("- ").unwrap();
    assert!(example.contains("<![CDATA[<path value>]]>"), "{usage}");
    let response = AiResponse::text(format!(
        "<response><actions>{}</actions></response>",
        example.replace("<path value>", "fixture.txt")
    ));
    assert_eq!(
        parser.parse(&response).unwrap().do_actions[0].args["path"],
        json!("fixture.txt")
    );

    let parser = XllmActionParser::new(&[ResolvedTool {
        name: "write_file".into(),
        args_schema: json!({
            "type": "object",
            "properties": {"path": {"type": "string"}, "content": {"type": "string"}},
            "required": ["path", "content"]
        }),
        ..tool
    }]);
    for content in ["", "   ", "path: fixture.txt"] {
        let response = AiResponse::text(format!(
            r#"<response><actions><write_file path="out.txt"><![CDATA[{content}]]></write_file></actions></response>"#
        ));
        let parsed = parser.parse(&response).unwrap();
        assert_eq!(parsed.do_actions[0].args["content"], json!(content));
    }
}

#[test]
fn result_extraction_json_xml_and_errors() {
    let fmt = ResultFormat::parse("result.report").unwrap();
    let v = extract_result(r#"{"report":"评审结论","n":1}"#, &fmt).unwrap();
    assert_eq!(
        v,
        ExtractedValue::Text {
            text: "评审结论".into()
        }
    );
    let v = extract_result("```json\n{\"report\": {\"a\": [1,2]}}\n```", &fmt).unwrap();
    assert_eq!(
        v,
        ExtractedValue::Json {
            value: json!({"a":[1,2]})
        }
    );
    let err = extract_result(r#"{"other":1}"#, &fmt).unwrap_err();
    assert!(err.to_string().contains("missing"), "{err}");
    let xml =
        "<response><intent>t</intent><report><![CDATA[done & dusted]]></report></response>";
    let v = extract_result(xml, &fmt).unwrap();
    assert_eq!(
        v,
        ExtractedValue::Text {
            text: "done & dusted".into()
        }
    );
    let v = extract_result("<r><report><a>1</a><b>2</b></report></r>", &fmt).unwrap();
    assert!(matches!(v, ExtractedValue::Xml { .. }));
    let err = extract_result("<r><report>1</report><report>2</report></r>", &fmt).unwrap_err();
    assert!(err.to_string().contains("matches 2"), "{err}");
    let err = extract_result("plain text", &fmt).unwrap_err();
    assert!(err.to_string().contains("neither JSON nor XML"), "{err}");
    let nested = ResultFormat::parse("result.a.b").unwrap();
    assert_eq!(
        extract_result(r#"{"a":{"b":"x"}}"#, &nested).unwrap(),
        ExtractedValue::Text { text: "x".into() }
    );
    assert!(ResultFormat::parse("bogus").is_err());
    assert_eq!(
        extract_result("anything", &ResultFormat::Raw).unwrap(),
        ExtractedValue::Text {
            text: "anything".into()
        }
    );
    assert!(ExtractedValue::Text {
        text: "{\"a\":1}".into()
    }
    .as_json()
    .is_ok());
    assert!(ExtractedValue::Text {
        text: "nope".into()
    }
    .as_json()
    .is_err());
}

#[tokio::test]
async fn run_persists_record_and_materials_in_order() {
    let env = Env::new();
    env.write("project/src/notes.txt", "line one\nline two\n");
    let llm = ScriptedLlm::new(vec![text("the answer")]);
    let input = TaskInput {
        user: Some("summarize".into()),
        attachments: vec![Attachment::File {
            path: PathBuf::from("notes.txt"),
        }],
        stdin: Some("piped material".into()),
        structured: None,
        base_dir: Some(env.workdir.clone()),
    };
    let outcome = env.run(input, env.overrides(), llm.clone()).await.unwrap();
    let rec = outcome.record().clone();
    assert_eq!(rec.status, RunStatus::Completed);
    assert_eq!(rec.result.as_ref().unwrap().raw, "the answer");
    assert_eq!(
        rec.result.as_ref().unwrap().extracted,
        Some(ExtractedValue::Text {
            text: "the answer".into()
        })
    );
    assert_eq!(rec.input.request_source, "explicit");
    assert_eq!(rec.input.stdin_role.as_deref(), Some("material"));
    assert_eq!(rec.input.attachments[0].label, "notes.txt");
    assert!(rec.input.attachments[0].sha256.is_some());
    let user = user_text(&llm.seen()[0]);
    let p_req = pos(&user, "summarize");
    let p_mat = pos(&user, "<material name=\"notes.txt\">");
    let p_stdin = pos(&user, "<stdin>");
    assert!(p_req < p_mat && p_mat < p_stdin);
    assert!(user.contains("line two"));
    assert!(user.contains("piped material"));

    // 磁盘记录 + 列表 + 状态
    let store = env.store();
    let on_disk = store.read_record(&rec.run_id).unwrap();
    assert_eq!(on_disk.status, RunStatus::Completed);
    assert!(
        on_disk.pending_input.is_none(),
        "pending input cleared after first snapshot"
    );
    assert!(store.list_snapshots(&rec.run_id).unwrap().len() >= 2);
    let listed = list_runs(&store, Some(&env.workdir), 20).unwrap();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].is_terminal && !listed[0].resumable);
    assert!(list_runs(&store, Some(&env.project()), 20)
        .unwrap()
        .is_empty());
    let (_, summary) = load_run(&store, &rec.run_id).unwrap();
    let view = build_result_view(&on_disk, &summary, None);
    assert_eq!(view.answer, Some(Value::String("the answer".into())));
    assert!(view.resume_command.is_none());
    assert_eq!(
        export_result(&on_disk, Some(&ResultFormat::Raw))
            .unwrap()
            .to_output_text(),
        "the answer"
    );
    assert!(store.read_record("missing").is_err());
}

#[tokio::test]
async fn stdin_becomes_request_when_nothing_else_and_empty_pipe_fails() {
    let env = Env::new();
    let llm = ScriptedLlm::new(vec![text("ok")]);
    let rec = env
        .run(
            TaskInput {
                stdin: Some("explain event-driven\n".into()),
                ..Default::default()
            },
            env.overrides(),
            llm.clone(),
        )
        .await
        .unwrap()
        .record()
        .clone();
    assert_eq!(rec.input.request_source, "stdin");
    assert_eq!(rec.input.request.as_deref(), Some("explain event-driven"));
    assert!(!user_text(&llm.seen()[0]).contains("<stdin>"));

    let err = env
        .run(
            TaskInput {
                user: Some("q".into()),
                stdin: Some("   \n".into()),
                ..Default::default()
            },
            env.overrides(),
            ScriptedLlm::new(vec![]),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, XllmError::Input(_)), "{err}");
    let err = env
        .run(
            TaskInput::default(),
            env.overrides(),
            ScriptedLlm::new(vec![]),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("no task request"), "{err}");
    let err = env
        .run(
            TaskInput::default().with_file("nope.txt"),
            env.overrides(),
            ScriptedLlm::new(vec![]),
        )
        .await
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("attachments were given without a task request"),
        "{err}"
    );
    let err = env
        .run(
            TaskInput::question("q").with_file("nope.txt"),
            env.overrides(),
            ScriptedLlm::new(vec![]),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("nope.txt"), "{err}");
}

#[tokio::test]
async fn rpc_http_timeout_pauses_without_retry_and_preserves_details() {
    for (status, reason) in [(504, "Gateway Timeout"), (408, "Request Timeout")] {
        let env = Env::new();
        let upstream_reason = "response head timeout after 60000ms";
        let message = format!("rpc call error: HTTP {status} {reason}: {upstream_reason}");
        let err = provider_error_from_rpc(
            "aicc helper.llm_chat failed",
            RPCErrors::Detailed(::kRPC::RPCErrorDetail::new(
                "http_error",
                message.clone(),
                Some(json!({"status": status})),
            )),
        );
        let llm = ScriptedLlm::new(vec![Err(err), text("must not retry automatically")]);
        let outcome = env
            .run(
                TaskInput::question("read this PDF"),
                env.overrides(),
                llm.clone(),
            )
            .await
            .unwrap();
        assert!(matches!(outcome, RunOutcome::Paused(_)));
        let record = outcome.record().last_error.as_ref().unwrap();
        assert!(record.recoverable);
        assert_eq!(record.kind, "provider_transient");
        assert!(record.message.contains("aicc helper.llm_chat failed"));
        assert!(record.message.contains(&message));
        assert_eq!(llm.calls(), 1);
    }
}

#[test]
fn rpc_http_timeout_does_not_reclassify_unrelated_errors() {
    for (code, data) in [
        ("http_error", Some(json!({"status": 500}))),
        ("http_error", None),
        ("other_error", Some(json!({"status": 504}))),
    ] {
        let err = provider_error_from_rpc(
            "aicc helper.llm_chat failed",
            RPCErrors::Detailed(::kRPC::RPCErrorDetail::new(code, "upstream failed", data)),
        );
        assert!(matches!(
            err,
            LLMComputeError::Provider {
                failure: ProviderFailure::Unknown,
                ..
            }
        ));
    }
}

/// The same AICC error both as a kRPC error and as a failed response.
async fn aicc_error_both_ways(error: AiccError) -> [LLMComputeError; 2] {
    let rpc_error =
        provider_error_from_rpc("aicc helper.llm_chat failed", error.to_krpc_error());
    let calls = Arc::new(StdMutex::new(Vec::new()));
    let mut response = aicc_success_response();
    response.status = AiMethodStatus::Failed;
    response.message = None;
    response.error = Some(error);
    let client = AiccClient::new_in_process(Box::new(RecordingAicc {
        calls: calls.clone(),
        response,
        route: None,
    }));
    let response_error =
        AiccLlmClient::infer_with_client(&client, aicc_inference_request("llm.chat"))
            .await
            .unwrap_err();
    assert_eq!(calls.lock().unwrap().len(), 1);
    [rpc_error, response_error]
}

#[tokio::test]
async fn aicc_retriable_flag_decides_recoverable_in_rpc_and_failed_responses() {
    for (code, status, retriable, recoverable) in [
        (AiccErrorCode::Timeout, 504, true, true),
        (AiccErrorCode::Timeout, 504, false, true),
        (AiccErrorCode::ProviderError, 504, true, true),
        (AiccErrorCode::ProviderError, 502, true, true),
        (AiccErrorCode::ProviderError, 503, true, true),
        (AiccErrorCode::ProviderError, 503, false, false),
        (AiccErrorCode::ProviderError, 504, false, false),
    ] {
        let message = format!("OpenAI HTTP {status}: server_is_overloaded");
        let mut error = AiccError::new(code, message.clone());
        error.retriable = retriable;
        error.details = Some(json!({"http_status": status, "retry_after_ms": 60000}));
        for error in aicc_error_both_ways(error).await {
            let record = XllmRun::classify_error(&error, &ProviderConfig::default());
            assert_eq!(
                record.recoverable, recoverable,
                "{code:?} {status} {retriable}"
            );
            if recoverable {
                assert_eq!(record.kind, "provider_transient");
            }
            assert!(record.message.contains(&message));
        }
    }
}

#[tokio::test]
async fn aicc_refusals_stay_refused_even_when_marked_retriable() {
    let mut error = AiccError::new(AiccErrorCode::QuotaExhausted, "a usage limit is used up");
    error.retriable = true;
    for error in aicc_error_both_ways(error).await {
        assert!(
            matches!(
                &error,
                LLMComputeError::Provider {
                    failure: ProviderFailure::Refused { code },
                    ..
                } if code == REFUSED_QUOTA_EXHAUSTED
            ),
            "{error:?}"
        );
        let record = XllmRun::classify_error(&error, &ProviderConfig::default());
        assert!(!record.recoverable);
        assert_eq!(record.kind, REFUSED_QUOTA_EXHAUSTED);
    }
}

#[tokio::test]
async fn aicc_routing_and_access_refusals_keep_distinct_recovery_conditions() {
    for (code, reason, hint) in [
        (
            AiccErrorCode::NoCandidateModel,
            REFUSED_NO_CANDIDATE_MODEL,
            "model inventory",
        ),
        (
            AiccErrorCode::UnsupportedOperation,
            REFUSED_UNSUPPORTED_OPERATION,
            "explicitly choose another model",
        ),
        (
            AiccErrorCode::PolicyDenied,
            REFUSED_POLICY_DENIED,
            "permission",
        ),
    ] {
        let mut refusal = AiccError::new(code, "request cannot be served");
        refusal.retriable = true;
        for error in aicc_error_both_ways(refusal).await {
            assert!(
                matches!(&error, LLMComputeError::Provider {
                    failure: ProviderFailure::Refused { code }, ..
                } if code == reason),
                "{error:?}"
            );
            let record = XllmRun::classify_error(&error, &ProviderConfig::default());
            assert!(!record.recoverable, "{reason}");
            assert_eq!(record.kind, reason);
            let condition = record.condition.unwrap();
            assert!(condition.contains(hint), "{reason}: {condition}");
            // AICC never switches models (design/aicc/aicc_router.md §9).
            assert!(!condition.contains("automatic"), "{reason}: {condition}");
        }
        assert!(!is_user_policy_refusal(reason));
    }
    for code in [
        REFUSED_QUOTA_EXHAUSTED,
        REFUSED_CREDIT_INSUFFICIENT,
        REFUSED_RESOURCE_NOT_PERMITTED,
        REFUSED_ATTRIBUTION_UNAVAILABLE,
    ] {
        assert!(is_user_policy_refusal(code));
    }
    assert!(!is_user_policy_refusal(REFUSED_CREDENTIALS));
}

#[tokio::test]
async fn a_provider_without_balance_pauses_the_run_until_it_is_topped_up() {
    let mut error = AiccError::new(
        AiccErrorCode::ProviderBalanceExhausted,
        "provider sn-ai-provider-default: OpenAI HTTP 429 Too Many Requests insufficient_balance: Insufficient credit balance.",
    );
    // Even a stray `retriable` never makes it retried.
    error.retriable = true;
    error.details = Some(json!({"provider_instance_name": "sn-ai-provider-default"}));
    for error in aicc_error_both_ways(error).await {
        assert!(
            matches!(&error, LLMComputeError::Provider {
                failure: ProviderFailure::Refused { code }, ..
            } if code == REFUSED_PROVIDER_BALANCE_EXHAUSTED),
            "{error:?}"
        );
        assert!(!error.infra_retry_safe(), "{error:?}");
        let record = XllmRun::classify_error(&error, &ProviderConfig::default());
        assert_eq!(record.kind, "provider_balance_exhausted");
        assert!(record.recoverable, "resumed once topped up");
        assert!(record.condition.unwrap().contains("top it up"));
    }
    // The Provider's account, not the user's AI policy.
    assert!(!is_user_policy_refusal(REFUSED_PROVIDER_BALANCE_EXHAUSTED));
}

#[tokio::test]
async fn aicc_context_refusals_are_context_limits() {
    let context = AiccError::new(AiccErrorCode::ContextLengthExceeded, "context is too long");
    // A Provider that rejects the body size (AICC marks it retriable).
    let mut too_large = AiccError::new(AiccErrorCode::ProviderError, "HTTP 413");
    too_large.retriable = true;
    too_large.details = Some(json!({"http_status": 413}));
    for error in [context, too_large] {
        for error in aicc_error_both_ways(error).await {
            assert!(
                matches!(
                    error,
                    LLMComputeError::Provider {
                        failure: ProviderFailure::ContextLimit,
                        ..
                    }
                ),
                "{error:?}"
            );
        }
    }
}

fn rpc_payload_too_large() -> LLMComputeError {
    provider_error_from_rpc(
        "aicc helper.llm_chat failed",
        RPCErrors::Detailed(::kRPC::RPCErrorDetail::new(
            "http_error",
            "rpc call error: 413 Payload Too Large",
            Some(json!({"status": 413})),
        )),
    )
}

#[tokio::test]
async fn rpc_payload_too_large_compacts_and_continues_the_same_run() {
    assert!(matches!(
        rpc_payload_too_large(),
        LLMComputeError::Provider {
            failure: ProviderFailure::ContextLimit,
            ..
        }
    ));
    let env = Env::new();
    let llm = ScriptedLlm::new(vec![
        tool_call(TOOL_SHELL, json!({"command":"echo before-limit"}), "c1"),
        Err(rpc_payload_too_large()),
        text("done after compaction"),
    ]);
    let overrides = TaskOverrides {
        tools: Some(true),
        ..env.overrides()
    };
    let o = env
        .run(TaskInput::question("run it"), overrides, llm.clone())
        .await
        .unwrap();
    assert!(
        matches!(o, RunOutcome::Completed(_)),
        "{:?}",
        o.record().last_error
    );
    assert_eq!(o.record().compactions, 1);
    assert_eq!(llm.calls(), 3);
}

#[tokio::test]
async fn aicc_retriable_provider_error_pauses_the_run() {
    let mut error = AiccError::new(
        AiccErrorCode::ProviderError,
        "server_is_overloaded: Please try again later.",
    );
    error.retriable = true;
    error.details = Some(json!({"http_status": 503, "retry_after_ms": 60000}));
    let rpc_error =
        provider_error_from_rpc("aicc helper.llm_chat failed", error.to_krpc_error());
    let env = Env::new();
    let llm = ScriptedLlm::new(vec![Err(rpc_error)]);
    let o = env
        .run(TaskInput::question("hello"), env.overrides(), llm.clone())
        .await
        .unwrap();
    assert!(matches!(o, RunOutcome::Paused(_)));
    let record = o.record().last_error.as_ref().unwrap();
    assert!(record.recoverable);
    assert_eq!(record.kind, "provider_transient");
    assert_eq!(llm.calls(), 1);

    error.retriable = false;
    let rpc_error =
        provider_error_from_rpc("aicc helper.llm_chat failed", error.to_krpc_error());
    let llm = ScriptedLlm::new(vec![Err(rpc_error)]);
    let o = env
        .run(TaskInput::question("hello"), env.overrides(), llm)
        .await
        .unwrap();
    assert!(matches!(o, RunOutcome::Failed(_)));
    assert!(!o.record().last_error.as_ref().unwrap().recoverable);
}

#[tokio::test]
async fn transient_provider_error_pauses_and_resume_completes_same_run() {
    let env = Env::new();
    let llm = ScriptedLlm::new(vec![Err(LLMComputeError::provider(
        ProviderFailure::Transient,
        "aicc down",
    ))]);
    let outcome = env
        .run(TaskInput::question("hello"), env.overrides(), llm.clone())
        .await
        .unwrap();
    let rec = outcome.record().clone();
    assert!(matches!(outcome, RunOutcome::Paused(_)));
    assert_eq!(rec.status, RunStatus::Paused);
    let err = rec.last_error.clone().unwrap();
    assert!(err.recoverable);
    assert_eq!(err.kind, "provider_transient");
    assert!(rec.latest_snapshot_idx.is_some());
    let store = env.store();
    let listed = list_runs(&store, Some(&env.workdir), 5).unwrap();
    assert!(listed[0].resumable && !listed[0].is_terminal);

    // 第二次 resume 仍失败：仍可恢复，不因次数变终态。
    let llm2 = ScriptedLlm::new(vec![Err(LLMComputeError::Timeout)]);
    let start = XllmRun::resume(
        &store,
        None,
        Some(&env.workdir),
        ResumeLimits::default(),
        env.deps(llm2),
    )
    .await
    .unwrap();
    let ResumeStart::Run(mut run) = start else {
        panic!("expected run")
    };
    assert_eq!(run.run_id(), rec.run_id);
    let o2 = run.execute().await.unwrap();
    assert!(matches!(o2, RunOutcome::Paused(_)));
    assert_eq!(
        o2.record().last_error.as_ref().unwrap().kind,
        "provider_timeout"
    );
    drop(run);

    // 服务恢复：同一 run_id 完成，原始输入沿用。
    let llm3 = ScriptedLlm::new(vec![text("recovered")]);
    let start = XllmRun::resume(
        &store,
        Some(&rec.run_id),
        None,
        ResumeLimits::default(),
        env.deps(llm3.clone()),
    )
    .await
    .unwrap();
    let ResumeStart::Run(mut run) = start else {
        panic!("expected run")
    };
    let o3 = run.execute().await.unwrap();
    assert!(matches!(o3, RunOutcome::Completed(_)));
    assert_eq!(o3.record().run_id, rec.run_id);
    assert_eq!(o3.record().result.as_ref().unwrap().raw, "recovered");
    assert!(user_text(&llm3.seen()[0]).contains("hello"));
    assert!(llm3.seen()[0]
        .messages
        .iter()
        .any(|m| m.role == AiRole::System));
    drop(run);

    // 终态 resume 只返回记录；带限制参数报错。
    match XllmRun::resume(
        &store,
        Some(&rec.run_id),
        None,
        ResumeLimits::default(),
        env.deps(ScriptedLlm::new(vec![])),
    )
    .await
    .unwrap()
    {
        ResumeStart::Terminal(r) => assert_eq!(r.status, RunStatus::Completed),
        ResumeStart::Run(_) => panic!("terminal run must not re-run"),
    }
    let err = XllmRun::resume(
        &store,
        Some(&rec.run_id),
        None,
        ResumeLimits {
            max_tool_iterations: Some(20),
            ..Default::default()
        },
        env.deps(ScriptedLlm::new(vec![])),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, XllmError::RunTerminal { .. }), "{err}");
    // 没有未完成任务时 resume 明确失败。
    let err = XllmRun::resume(
        &store,
        None,
        Some(&env.workdir),
        ResumeLimits::default(),
        env.deps(ScriptedLlm::new(vec![])),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, XllmError::NotResumable { .. }), "{err}");
}

#[tokio::test]
async fn permanent_and_credential_errors_are_classified() {
    let env = Env::new();
    for message in ["model xyz not found", "max_tokens exceeds the model limit"] {
        let llm = ScriptedLlm::new(vec![Err(LLMComputeError::provider(
            ProviderFailure::Permanent,
            message,
        ))]);
        let o = env
            .run(TaskInput::question("q"), env.overrides(), llm)
            .await
            .unwrap();
        assert!(matches!(o, RunOutcome::Failed(_)), "{message}");
        let e = o.record().last_error.clone().unwrap();
        assert!(!e.recoverable);
        assert_eq!(e.kind, "provider_permanent");
    }

    for rpc in [
        RPCErrors::TokenExpired("expired".into()),
        RPCErrors::InvalidToken("bad signature".into()),
        RPCErrors::NoPermission("denied".into()),
        RPCErrors::Detailed(::kRPC::RPCErrorDetail::new(
            "http_error",
            "rpc call error: 401 Unauthorized",
            Some(json!({"status": 401})),
        )),
        RPCErrors::Detailed(::kRPC::RPCErrorDetail::new(
            "http_error",
            "rpc call error: 403 Forbidden",
            Some(json!({"status": 403})),
        )),
    ] {
        let error = provider_error_from_rpc("aicc helper.llm_chat failed", rpc);
        assert!(
            matches!(
                &error,
                LLMComputeError::Provider {
                    failure: ProviderFailure::Refused { code },
                    ..
                } if code == REFUSED_CREDENTIALS
            ),
            "{error:?}"
        );
        let llm = ScriptedLlm::new(vec![Err(error)]);
        let o = env
            .run(TaskInput::question("q"), env.overrides(), llm)
            .await
            .unwrap();
        assert!(matches!(o, RunOutcome::Paused(_)));
        let e = o.record().last_error.clone().unwrap();
        assert!(e.recoverable);
        assert_eq!(e.kind, REFUSED_CREDENTIALS);
        assert!(e.condition.unwrap().contains("credential"));
    }

    let llm = ScriptedLlm::new(vec![Err(LLMComputeError::provider(
        ProviderFailure::Unknown,
        "?",
    ))]);
    let o = env
        .run(TaskInput::question("q"), env.overrides(), llm)
        .await
        .unwrap();
    assert!(matches!(o, RunOutcome::Failed(_)));
}

#[tokio::test]
async fn tool_iteration_limit_ends_in_limit_reached_and_artifacts_are_tracked() {
    let env = Env::new();
    let llm = ScriptedLlm::new(vec![
        tool_call("write_file", json!({"path":"out.txt","content":"x"}), "c1"),
        tool_call(TOOL_SHELL, json!({"command":"echo hi"}), "c2"),
        text("never reached"),
    ]);
    let overrides = TaskOverrides {
        tools: Some(true),
        max_tool_iterations: Some(1),
        ..env.overrides()
    };
    let o = env
        .run(
            TaskInput::question("write then run"),
            overrides,
            llm.clone(),
        )
        .await
        .unwrap();
    assert!(matches!(o, RunOutcome::LimitReached(_)), "{:?}", o.status());
    let rec = o.record();
    assert!(rec
        .limit_reason
        .as_ref()
        .unwrap()
        .contains("tool iteration"));
    assert_eq!(rec.artifacts.len(), 1);
    assert!(rec.artifacts[0].ends_with("out.txt"));
    assert_eq!(
        std::fs::read_to_string(env.workdir.join("out.txt")).unwrap(),
        "x"
    );
    assert_eq!(
        llm.calls(),
        2,
        "one tool iteration then the limit stops before the next tool"
    );
    assert!(
        !llm.seen()[1].allow_tool_calls,
        "no tool iterations left => no tools advertised"
    );
    // 终态：resume 只展示。
    match XllmRun::resume(
        &env.store(),
        Some(&rec.run_id),
        None,
        ResumeLimits::default(),
        env.deps(ScriptedLlm::new(vec![])),
    )
    .await
    .unwrap()
    {
        ResumeStart::Terminal(r) => assert_eq!(r.status, RunStatus::LimitReached),
        _ => panic!(),
    }
}

#[tokio::test]
async fn function_call_tool_loop_completes_with_observation() {
    let env = Env::new();
    let llm = ScriptedLlm::new(vec![
        tool_call(TOOL_SHELL, json!({"command":"echo tool-output-42"}), "c1"),
        text("saw 42"),
    ]);
    let overrides = TaskOverrides {
        tools: Some(true),
        ..env.overrides()
    };
    let o = env
        .run(TaskInput::question("run it"), overrides, llm.clone())
        .await
        .unwrap();
    assert!(matches!(o, RunOutcome::Completed(_)));
    let second = &llm.seen()[1];
    let joined: String = second
        .messages
        .iter()
        .map(|m| serde_json::to_string(m).unwrap())
        .collect();
    assert!(joined.contains("tool-output-42"));
    assert_eq!(o.record().usage.llm_requests, 2);
}

#[tokio::test]
async fn hosted_xml_final_report_waits_for_session_validation() {
    let env = Env::new();
    env.write(
        "project/.llm_context",
        "loop_model: behavior\nresult_format: result.report\n",
    );
    let llm = ScriptedLlm::new(vec![text(
        r#"<response><report end="true">proposed final</report><artifacts>["missing.txt"]</artifacts></response>"#,
    )]);
    let deps = env.deps(llm.clone());
    let prepared = XllmTask::prepare(
        &env.workdir,
        TaskInput::question("finish"),
        env.overrides(),
        &deps,
    )
    .await
    .unwrap();
    let mut run = XllmRun::start(prepared, deps).await.unwrap();
    run.update(|record| {
        record.host = Some(HostRunInfo {
            assembled_by: "libopendan".into(),
            session_id: Some("session".into()),
            runtime_kind: None,
            runtime_id: None,
            env_check: Value::Null,
            extra: Value::Null,
        })
    })
    .unwrap();
    let outcome = run.execute().await.unwrap();
    assert!(matches!(outcome, RunOutcome::Paused(_)));
    let record = outcome.record();
    assert!(record.result.is_none());
    assert!(record.handover.is_none());
    let snapshot = env
        .store()
        .get_snapshot(&record.run_id, record.latest_snapshot_idx.unwrap())
        .unwrap();
    assert!(snapshot.state.report_end);
    assert_eq!(
        report_artifacts(snapshot.state.steps.last().unwrap().report_result.as_ref()),
        vec!["missing.txt"]
    );
    assert_eq!(llm.calls(), 1);
    drop(run);
    let takeover = ScriptedLlm::new(vec![]);
    for _ in 0..2 {
        let result = XllmRun::resume(
            &env.store(),
            Some(&record.run_id),
            None,
            ResumeLimits::default(),
            env.deps(takeover.clone()),
        )
        .await;
        match result {
            Err(XllmError::NotResumable { reason, .. }) => {
                assert!(reason.contains("Session host validation"))
            }
            _ => panic!("hosted final report must return to the Session host"),
        }
    }
    assert_eq!(takeover.calls(), 0);
}

#[tokio::test]
async fn behavior_progress_report_continues_until_explicit_final_report() {
    let env = Env::new();
    env.write(
        "project/.llm_context",
        "loop_model: behavior\nresult_format: result.report\n",
    );
    let llm = ScriptedLlm::new(vec![text(
        "<response><report>intermediate finding</report></response>",
    )]);
    let outcome = env
        .run(
            TaskInput::question("verify it"),
            env.overrides(),
            llm.clone(),
        )
        .await
        .unwrap();
    // A progress report alone yields: the run pauses, it is not done.
    assert!(matches!(outcome, RunOutcome::Paused(_)), "{outcome:?}");
    let paused = outcome.record();
    let pause = paused.last_error.as_ref().unwrap();
    assert_eq!((pause.kind.as_str(), pause.message.as_str()), ("yield", "intermediate finding"));
    let llm = ScriptedLlm::new(vec![text(
        r#"<response><report end="true">verified final finding</report></response>"#,
    )]);
    let ResumeStart::Run(mut run) = XllmRun::resume(
        &env.store(),
        Some(&paused.run_id),
        None,
        ResumeLimits::default(),
        env.deps(llm.clone()),
    )
    .await
    .unwrap() else {
        panic!("a yielded run is resumable")
    };
    run.inject_input("go on and verify").unwrap();
    let outcome = run.execute().await.unwrap();
    drop(run);
    assert!(matches!(outcome, RunOutcome::Completed(_)), "{outcome:?}");
    assert!(format!("{:?}", llm.seen()[0].messages).contains("go on and verify"));
    let record = outcome.record();
    assert_eq!(
        record.result.as_ref().unwrap().extracted,
        Some(ExtractedValue::Text {
            text: "verified final finding".into()
        })
    );
    assert!(record
        .config
        .tools
        .native
        .iter()
        .all(|tool| tool.name != "report"));
    assert!(record
        .config
        .tools
        .actions
        .iter()
        .all(|tool| tool.name != "report"));
    let snapshot = env
        .store()
        .get_snapshot(&record.run_id, record.latest_snapshot_idx.unwrap())
        .unwrap();
    assert!(snapshot.state.report_end);
    assert_eq!(
        snapshot.state.last_report.as_deref(),
        Some("verified final finding")
    );
    assert_eq!(
        snapshot.state.steps.last().unwrap().self_report.as_deref(),
        Some("verified final finding")
    );
    let mut interrupted_record = record.clone();
    interrupted_record.status = RunStatus::Paused;
    interrupted_record.result = None;
    env.store().write_record(&interrupted_record).unwrap();
    let takeover_llm = ScriptedLlm::new(vec![]);
    let mut resumed = match XllmRun::resume(
        &env.store(),
        Some(&record.run_id),
        None,
        ResumeLimits::default(),
        env.deps(takeover_llm.clone()),
    )
    .await
    .unwrap()
    {
        ResumeStart::Run(run) => run,
        _ => panic!("expected resumable run"),
    };
    let recovered = resumed.execute().await.unwrap();
    assert!(matches!(recovered, RunOutcome::Completed(_)));
    assert_eq!(takeover_llm.calls(), 0);
    assert_eq!(recovered.record().result, record.result);
}

#[tokio::test]
async fn behavior_final_report_conflicts_do_not_dispatch_native_or_xml_actions() {
    for native in [false, true] {
        let env = Env::new();
        env.write(
            "project/.llm_context",
            &format!("loop_model: behavior\nresult_format: result.report\ntools:\n  enabled: true\n  tools2actions: {}\n", !native),
        );
        let conflict = if native {
            Ok(AiResponse::from_parts(
                Some(
                    r#"<response><report end="true">invalid final</report></response>"#.into(),
                ),
                vec![AiToolCall {
                    name: "write_file".into(),
                    args: HashMap::from([
                        ("path".into(), json!("must-not-exist.txt")),
                        ("content".into(), json!("side effect")),
                    ]),
                    call_id: "conflict-native".into(),
                }],
                vec![],
            ))
        } else {
            text(
                r#"<response><report end="true">invalid final</report><actions><write_file path="must-not-exist.txt">side effect</write_file></actions></response>"#,
            )
        };
        let llm = ScriptedLlm::new(vec![
            conflict,
            text(r#"<response><report end="true">corrected final</report></response>"#),
        ]);
        let outcome = env
            .run(
                TaskInput::question("verify protocol"),
                env.overrides(),
                llm.clone(),
            )
            .await
            .unwrap();
        assert!(matches!(outcome, RunOutcome::Completed(_)), "{outcome:?}");
        assert_eq!(llm.calls(), 2);
        assert!(!env.workdir.join("must-not-exist.txt").exists());
        assert_eq!(
            outcome.record().result.as_ref().unwrap().extracted,
            Some(ExtractedValue::Text {
                text: "corrected final".into()
            })
        );
    }
}

#[tokio::test]
async fn behavior_loop_end_to_end_with_tools2actions() {
    let env = Env::new();
    env.write(
        "project/.llm_context",
        "loop_model: behavior\nresult_format: result.report\ntools:\n  enabled: true\n  tools2actions: true\n",
    );
    let llm = ScriptedLlm::new(vec![
        text("<response><intent>run</intent><actions><shell><![CDATA[echo behavior-77]]></shell></actions></response>"),
        text("<response><observation>saw it</observation><report end=\"true\"><![CDATA[{\"report\":\"结论 77\"}]]></report></response>"),
    ]);
    let o = env
        .run(TaskInput::question("do it"), env.overrides(), llm.clone())
        .await
        .unwrap();
    assert!(
        matches!(o, RunOutcome::Completed(_)),
        "{:?}",
        o.record().last_error
    );
    let rec = o.record();
    assert_eq!(rec.config.loop_model, LoopModel::Behavior);
    assert!(rec.config.tools.native.is_empty());
    assert_eq!(rec.config.tools.actions.len(), 7);
    assert!(rec.config.tools.exec_enabled);
    let sys = system_text(&llm.seen()[0]);
    assert!(sys.contains("Available actions:"));
    assert!(sys.contains("<shell"), "{sys}");
    assert!(sys.contains("Behavior actions available in this run"));
    assert!(!llm.seen()[0].allow_tool_calls || llm.seen()[0].tool_names.is_empty());
    let second = user_text(&llm.seen()[1]);
    assert!(
        second.contains("behavior-77"),
        "action result must be rendered back:\n{second}"
    );
    let res = rec.result.as_ref().unwrap();
    assert!(res.raw.starts_with("<response>"));
    assert_eq!(
        res.extracted,
        Some(ExtractedValue::Text {
            text: "{\"report\":\"结论 77\"}".into()
        })
    );
    // 从原文换一种提取方式
    assert_eq!(
        export_result(
            rec,
            Some(&ResultFormat::parse("result.observation").unwrap())
        )
        .unwrap()
        .to_output_text(),
        "saw it"
    );
}

#[tokio::test]
async fn behavior_file_actions_respect_arguments_and_persist_tool_iteration_limit() {
    let env = Env::new();
    env.write(
        "project/.llm_context",
        "loop_model: behavior\nmax_tool_iterations: 2\ntools:\n  enabled: true\n  tools2actions: true\n",
    );
    std::fs::write(env.workdir.join("fixture.txt"), "behavior-fixture-3142").unwrap();
    let llm = ScriptedLlm::new(vec![
        text(r#"<response><actions><read_file path="fixture.txt"><![CDATA[]]></read_file></actions></response>"#),
        text("<response><actions><read_file><![CDATA[missing.txt]]></read_file></actions></response>"),
        text(r#"<response><actions><write_file path="excess.txt"><![CDATA[excess]]></write_file></actions></response>"#),
    ]);
    let outcome = env
        .run(
            TaskInput::question("read fixture"),
            env.overrides(),
            llm.clone(),
        )
        .await
        .unwrap();
    assert!(
        matches!(outcome, RunOutcome::LimitReached(_)),
        "{:?}",
        outcome.status()
    );
    assert_eq!(llm.calls(), 3);
    assert!(user_text(&llm.seen()[1]).contains("behavior-fixture-3142"));
    assert!(!env.workdir.join("excess.txt").exists());
    let record = outcome.record();
    assert!(record
        .limit_reason
        .as_ref()
        .unwrap()
        .contains("tool iteration"));
    let snapshot = env
        .store()
        .get_snapshot(&record.run_id, record.latest_snapshot_idx.unwrap())
        .unwrap();
    assert_eq!(snapshot.state.tool_iterations_left, 0);
    let steps: Vec<_> = snapshot
        .state
        .steps
        .iter()
        .chain(snapshot.state.last_step.iter())
        .collect();
    assert_eq!(steps.len(), 2);
    assert!(matches!(
        steps[0].action_results[0],
        Observation::Success { .. }
    ));
    assert!(matches!(
        steps[1].action_results[0],
        Observation::Error { .. }
    ));
}

#[tokio::test]
async fn json_flag_is_validated_after_extraction() {
    let env = Env::new();
    let o = env
        .run(
            TaskInput::question("q"),
            TaskOverrides {
                json: true,
                ..env.overrides()
            },
            ScriptedLlm::new(vec![text("not json")]),
        )
        .await
        .unwrap();
    let res = o.record().result.clone().unwrap();
    assert_eq!(res.json_valid, Some(false));
    assert!(res.json_error.is_some());
    let o = env
        .run(
            TaskInput::question("q"),
            TaskOverrides {
                json: true,
                ..env.overrides()
            },
            ScriptedLlm::new(vec![text("{\"a\": 1}")]),
        )
        .await
        .unwrap();
    assert_eq!(o.record().result.as_ref().unwrap().json_valid, Some(true));
    let err = XllmTask::prepare(
        &env.workdir,
        TaskInput::question("q"),
        TaskOverrides {
            json: true,
            loop_model: Some(LoopModel::Behavior),
            ..env.overrides()
        },
        &env.deps(ScriptedLlm::new(vec![])),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, XllmError::Capability(_)), "{err}");
}

#[tokio::test]
async fn runs_dir_none_uses_memory_store() {
    let env = Env::new();
    env.write("project/.llm_context", "runs_dir: none\n");
    let deps = env.deps(ScriptedLlm::new(vec![text("ok")]));
    let prepared = XllmTask::prepare(
        &env.workdir,
        TaskInput::question("q"),
        TaskOverrides::default(),
        &deps,
    )
    .await
    .unwrap();
    assert!(!prepared.store.is_persistent());
    let mut run = XllmRun::start(prepared, deps).await.unwrap();
    let o = run.execute().await.unwrap();
    assert!(matches!(o, RunOutcome::Completed(_)));
    assert!(!env.runs_dir.exists());
}

#[tokio::test]
async fn tool_enabled_runs_are_exclusive_per_workdir() {
    let env = Env::new();
    let deps_a = env.deps(ScriptedLlm::new(vec![]));
    let prepared = XllmTask::prepare(
        &env.workdir,
        TaskInput::question("a"),
        TaskOverrides {
            tools: Some(true),
            ..env.overrides()
        },
        &deps_a,
    )
    .await
    .unwrap();
    let run_a = XllmRun::start(prepared, deps_a).await.unwrap();

    let deps_b = env.deps(ScriptedLlm::new(vec![]));
    let prepared_b = XllmTask::prepare(
        &env.workdir,
        TaskInput::question("b"),
        TaskOverrides {
            tools: Some(true),
            ..env.overrides()
        },
        &deps_b,
    )
    .await
    .unwrap();
    let err = XllmRun::start(prepared_b, deps_b).await.unwrap_err();
    match err {
        XllmError::WorkdirBusy { run_id, .. } => {
            if cfg!(windows) {
                assert_eq!(run_id, "unknown");
            } else {
                assert_eq!(run_id, run_a.run_id());
            }
        }
        other => panic!("unexpected: {other}"),
    }
    // 无工具任务可并行。
    let deps_c = env.deps(ScriptedLlm::new(vec![text("c")]));
    let prepared_c = XllmTask::prepare(
        &env.workdir,
        TaskInput::question("c"),
        env.overrides(),
        &deps_c,
    )
    .await
    .unwrap();
    let mut run_c = XllmRun::start(prepared_c, deps_c).await.unwrap();
    assert!(matches!(
        run_c.execute().await.unwrap(),
        RunOutcome::Completed(_)
    ));
    // 同一 Run 不能被另一个进程/句柄重复推进。
    let err = XllmRun::resume(
        &env.store(),
        Some(run_a.run_id()),
        None,
        ResumeLimits::default(),
        env.deps(ScriptedLlm::new(vec![])),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, XllmError::RunBusy { .. }), "{err}");
    // 记录仍是 running 且进程活着 → 列表显示执行中。
    let listed = list_runs(&env.store(), Some(&env.workdir), 10).unwrap();
    let a = listed.iter().find(|s| s.run_id == run_a.run_id()).unwrap();
    assert_eq!(a.status, RunStatus::Running);
    assert!(!a.stale_running);
    drop(run_a);
    // 锁释放后：残留的 running 记录被识别为已中断、可恢复。
    let listed = list_runs(&env.store(), Some(&env.workdir), 10).unwrap();
    let a = listed.iter().find(|s| s.run_id != run_c.run_id()).unwrap();
    assert_eq!(a.status, RunStatus::Interrupted);
    assert!(a.stale_running && a.resumable);
    drop(run_c);
    // 从 pending_input 恢复（尚无快照）。
    let llm = ScriptedLlm::new(vec![text("resumed a")]);
    let ResumeStart::Run(mut run) = XllmRun::resume(
        &env.store(),
        Some(&a.run_id),
        None,
        ResumeLimits::default(),
        env.deps(llm.clone()),
    )
    .await
    .unwrap() else {
        panic!()
    };
    let o = run.execute().await.unwrap();
    assert!(matches!(o, RunOutcome::Completed(_)));
    assert!(user_text(&llm.seen()[0]).contains('a'));
}

#[tokio::test]
async fn interrupt_is_saved_and_resumable() {
    let env = Env::new();
    let deps = env.deps(ScriptedLlm::new(vec![text("late")]));
    let prepared = XllmTask::prepare(
        &env.workdir,
        TaskInput::question("q"),
        env.overrides(),
        &deps,
    )
    .await
    .unwrap();
    let mut run = XllmRun::start(prepared, deps).await.unwrap();
    run.interrupter().interrupt("user interrupt (test)");
    let o = run.execute().await.unwrap();
    assert!(matches!(o, RunOutcome::Interrupted(_)));
    assert_eq!(
        o.record().interrupt_reason.as_deref(),
        Some("user interrupt (test)")
    );
    drop(run);
    let llm = ScriptedLlm::new(vec![text("after")]);
    let ResumeStart::Run(mut run) = XllmRun::resume(
        &env.store(),
        None,
        Some(&env.workdir),
        ResumeLimits::default(),
        env.deps(llm),
    )
    .await
    .unwrap() else {
        panic!()
    };
    let o = run.execute().await.unwrap();
    assert_eq!(o.record().result.as_ref().unwrap().raw, "after");
}

#[tokio::test]
async fn file_model_stage_feeds_analysis_to_main_model() {
    let env = Env::new();
    env.write("project/.llm_context", "file_model: llm.vision\n");
    let png = env.workdir.join("shot.png");
    std::fs::write(&png, b"\x89PNG\r\n\x1a\nfake").unwrap();
    let llm = ScriptedLlm::new(vec![text("a red button"), text("it is red")]);
    let input = TaskInput::question("what colour?").with_image(png.display().to_string());
    let o = env.run(input, env.overrides(), llm.clone()).await.unwrap();
    assert!(matches!(o, RunOutcome::Completed(_)));
    let rec = o.record();
    let seen = llm.seen();
    assert_eq!(seen[0].model, "llm.vision");
    assert!(seen[0].messages.iter().any(|m| m
        .content
        .iter()
        .any(|c| matches!(c, AiContent::Image { .. }))));
    assert!(user_text(&seen[0]).contains("what colour?"));
    assert_eq!(seen[1].model, "llm.chat");
    assert!(!seen[1].messages.iter().any(|m| m
        .content
        .iter()
        .any(|c| matches!(c, AiContent::Image { .. }))));
    assert!(user_text(&seen[1]).contains("<image_analysis model=\"llm.vision\">"));
    assert!(user_text(&seen[1]).contains("a red button"));
    assert_eq!(
        rec.file_model_stage.as_ref().unwrap().analysis,
        "a red button"
    );
    assert_eq!(rec.usage.llm_requests, 2);
    assert_eq!(rec.input.attachments[0].mime.as_deref(), Some("image/png"));

    // 未配置 file_model：主模型直接收到图片。
    let env2 = Env::new();
    let png2 = env2.workdir.join("s.jpg");
    std::fs::write(&png2, b"\xff\xd8\xff").unwrap();
    let llm2 = ScriptedLlm::new(vec![text("ok")]);
    env2.run(
        TaskInput::question("q").with_image(png2.display().to_string()),
        env2.overrides(),
        llm2.clone(),
    )
    .await
    .unwrap();
    assert!(llm2.seen()[0].messages.iter().any(|m| m
        .content
        .iter()
        .any(|c| matches!(c, AiContent::Image { .. }))));
    // 不支持的格式 / 不存在的图片
    let err = env2
        .run(
            TaskInput::question("q").with_image("x.gif"),
            env2.overrides(),
            ScriptedLlm::new(vec![]),
        )
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("unsupported image format"),
        "{err}"
    );

    // 文件阶段失败（可恢复）→ 暂停；resume 重做文件阶段。
    let env3 = Env::new();
    env3.write("project/.llm_context", "file_model: llm.vision\n");
    let png3 = env3.workdir.join("shot.png");
    std::fs::write(&png3, b"\x89PNG\r\n\x1a\nfake").unwrap();
    let llm3 = ScriptedLlm::new(vec![Err(LLMComputeError::Timeout)]);
    let o = env3
        .run(
            TaskInput::question("q").with_image(png3.display().to_string()),
            env3.overrides(),
            llm3,
        )
        .await
        .unwrap();
    assert!(matches!(o, RunOutcome::Paused(_)));
    assert_eq!(o.record().last_error.as_ref().unwrap().phase, "file_model");
    std::fs::remove_file(&png3).unwrap(); // 原图消失也不影响恢复
    let llm4 = ScriptedLlm::new(vec![text("analysis"), text("final")]);
    let ResumeStart::Run(mut run) = XllmRun::resume(
        &env3.store(),
        None,
        Some(&env3.workdir),
        ResumeLimits::default(),
        env3.deps(llm4.clone()),
    )
    .await
    .unwrap() else {
        panic!()
    };
    let o = run.execute().await.unwrap();
    assert!(matches!(o, RunOutcome::Completed(_)));
    assert_eq!(llm4.seen()[0].model, "llm.vision");
    assert_eq!(o.record().result.as_ref().unwrap().raw, "final");
}

#[tokio::test]
async fn structured_input_gets_protocol_and_skips_group_defaults() {
    let env = Env::new();
    env.write("project/.llm_context", PARENT_CONFIG);
    env.write("project/checkpr.yaml", CHECKPR_GROUP);
    let llm = ScriptedLlm::new(vec![text("{\"x\":1}")]);
    let input = TaskInput::structured(vec![
        AiMessage::text(AiRole::System, "custom sys"),
        AiMessage::text(AiRole::User, "custom user"),
    ]);
    let o = env
        .run(
            input,
            TaskOverrides {
                json: true,
                ..env.overrides()
            },
            llm.clone(),
        )
        .await
        .unwrap();
    assert!(matches!(o, RunOutcome::Completed(_)));
    let seen = llm.seen();
    assert!(seen[0].force_json);
    assert_eq!(seen[0].messages.len(), 3);
    assert!(seen[0].messages[0]
        .text_content()
        .contains("## runtime_protocol"));
    assert_eq!(seen[0].messages[1].text_content(), "custom sys");
    assert!(!seen[0].messages[0]
        .text_content()
        .contains("You are a code reviewer"));
    assert!(
        !o.record().config.tools.enabled,
        "unselected group tools do not apply"
    );
    assert_eq!(o.record().input.request_source, "structured");
    let err = env
        .run(
            TaskInput {
                structured: Some(vec![]),
                user: Some("x".into()),
                ..Default::default()
            },
            env.overrides(),
            ScriptedLlm::new(vec![]),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("mutually exclusive"), "{err}");
}

#[tokio::test]
async fn resume_limits_raise_tool_iterations_without_resetting_consumed() {
    for behavior in [false, true] {
        let env = Env::new();
        if behavior {
            env.write(
                "project/.llm_context",
                "loop_model: behavior\ntools:\n  tools2actions: true\n",
            );
        }
        let llm = ScriptedLlm::new(vec![
            if behavior {
                text(
                    "<response><actions><shell><![CDATA[echo one]]></shell></actions></response>",
                )
            } else {
                tool_call(TOOL_SHELL, json!({"command":"echo one"}), "c1")
            },
            Err(LLMComputeError::provider(ProviderFailure::Transient, "x")),
        ]);
        let o = env
            .run(
                TaskInput::question("q"),
                TaskOverrides {
                    tools: Some(true),
                    max_tool_iterations: Some(2),
                    ..env.overrides()
                },
                llm,
            )
            .await
            .unwrap();
        assert!(matches!(o, RunOutcome::Paused(_)));
        let run_id = o.record().run_id.clone();
        let snap = env
            .store()
            .get_snapshot(&run_id, o.record().latest_snapshot_idx.unwrap())
            .unwrap();
        assert_eq!(snap.state.tool_iterations_left, 1);
        let ResumeStart::Run(run) = XllmRun::resume(
            &env.store(),
            Some(&run_id),
            None,
            ResumeLimits {
                max_tool_iterations: Some(5),
                timeout_secs: Some(42),
                ..Default::default()
            },
            env.deps(ScriptedLlm::new(vec![])),
        )
        .await
        .unwrap() else {
            panic!()
        };
        let rec = run.record();
        assert_eq!(rec.config.limits.max_tool_iterations, 5);
        assert_eq!(rec.config.limits.timeout_secs, 42);
        // 新快照会在下一次推理前提交；这里直接检查内存中的上下文状态。
        let s = run.ctx.as_ref().unwrap().snapshot();
        assert_eq!(
            s.state.tool_iterations_left, 4,
            "consumed tool iteration is not refunded"
        );
        assert_eq!(s.request.budget.max_wallclock_ms, Some(42_000));
    }
}

/// Resume (freeze TODO F6): the model is shown the tool specs saved
/// in run.json, not the re-expanded ones; a saved tool the executor
/// cannot dispatch makes the run not resumable.
#[tokio::test]
async fn resume_advertises_the_saved_tool_specs() {
    let description = |req: &SeenRequest| {
        req.tool_specs
            .iter()
            .find(|s| s.name == "read_file")
            .map(|s| s.description.clone())
            .expect("read_file advertised")
    };
    async fn paused(env: &Env) -> (RunRecord, SeenRequest) {
        let overrides = TaskOverrides {
            tools: Some(true),
            ..env.overrides()
        };
        let llm = ScriptedLlm::new(vec![Err(LLMComputeError::provider(
            ProviderFailure::Transient,
            "down",
        ))]);
        let o = env
            .run(TaskInput::question("q"), overrides, llm.clone())
            .await
            .unwrap();
        assert!(matches!(o, RunOutcome::Paused(_)));
        (o.record().clone(), llm.seen()[0].clone())
    }

    let env = Env::new();
    let (mut record, first) = paused(&env).await;
    let store = env.store();
    record
        .config
        .tools
        .native
        .iter_mut()
        .find(|t| t.name == "read_file")
        .unwrap()
        .description = "read_file as the run was started".into();
    store.write_record(&record).unwrap();
    let llm = ScriptedLlm::new(vec![text("done")]);
    let ResumeStart::Run(mut run) = XllmRun::resume(
        &store,
        Some(&record.run_id),
        None,
        ResumeLimits::default(),
        env.deps(llm.clone()),
    )
    .await
    .unwrap() else {
        panic!("expected run")
    };
    assert!(matches!(run.execute().await.unwrap(), RunOutcome::Completed(_)));
    assert_ne!(description(&first), "read_file as the run was started");
    assert_eq!(description(&llm.seen()[0]), "read_file as the run was started");
    assert_eq!(llm.seen()[0].tool_names, first.tool_names);
    drop(run);

    let env = Env::new();
    let (mut record, _) = paused(&env).await;
    let store = env.store();
    record
        .config
        .tools
        .native
        .iter_mut()
        .find(|t| t.name == "read_file")
        .unwrap()
        .name = "read_file_v0".into();
    store.write_record(&record).unwrap();
    let err = XllmRun::resume(
        &store,
        Some(&record.run_id),
        None,
        ResumeLimits::default(),
        env.deps(ScriptedLlm::new(vec![])),
    )
    .await
    .err()
    .expect("not resumable");
    assert!(
        matches!(&err, XllmError::NotResumable { reason, .. } if reason.contains("read_file_v0")),
        "{err}"
    );
}

#[test]
fn xml_scanner_handles_nesting_cdata_and_self_closing() {
    let els = scan_xml_elements(
        "<a x=\"1\" y='2'><b><![CDATA[<a>not a tag</a>]]></b><a>inner</a><c/></a><d/>",
    );
    assert_eq!(els.len(), 2);
    assert_eq!(els[0].name, "a");
    assert_eq!(els[0].attr("x"), Some("1"));
    assert_eq!(els[0].attr("y"), Some("2"));
    let kids = els[0].children();
    assert_eq!(
        kids.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(),
        vec!["b", "a", "c"]
    );
    assert_eq!(kids[0].text(), "<a>not a tag</a>");
    assert!(kids[2].self_closing);
    assert_eq!(els[1].name, "d");
    // 缺失闭合标签容忍
    let els = scan_xml_elements("<report>unterminated");
    assert_eq!(els[0].text(), "unterminated");
    assert_eq!(strip_code_fences("```json\n{\"a\":1}\n```"), "{\"a\":1}");
    assert_eq!(element_text("a &lt;b&gt; <![CDATA[c<]]> d"), "a <b> c< d");
}

#[test]
fn config_path_resolution_and_run_ids() {
    let base = Path::new("/base/dir");
    assert_eq!(
        resolve_config_path("./x/../y", base),
        PathBuf::from("/base/dir/y")
    );
    assert_eq!(resolve_config_path("/abs", base), PathBuf::from("/abs"));
    let home = home_dir().unwrap();
    assert_eq!(
        resolve_config_path("~/.xllm/runs", base),
        home.join(".xllm/runs")
    );
    let a = generate_run_id();
    let b = generate_run_id();
    assert_ne!(a, b);
    assert_eq!(a.len(), "20260101-000000-abcdef".len());
    assert_eq!(section_default_name(20), "contexts");
    assert_eq!(resolve_section_key("env").unwrap(), 20);
    assert_eq!(resolve_section_key("110").unwrap(), 110);
}

#[tokio::test]
async fn cli_overrides_beat_files_and_untouched_fields_inherit() {
    let env = Env::new();
    env.write(
        "project/.llm_context",
        "model: file-model\nmax_tool_iterations: 4\nllm_timeout: 7\nresult_format: result.report\nrun_logs: warn\n",
    );
    let llm = ScriptedLlm::new(vec![text("{\"report\":\"r\"}")]);
    let o = env
        .run(
            TaskInput::question("q"),
            TaskOverrides {
                model: Some("cli-model".into()),
                ..env.overrides()
            },
            llm.clone(),
        )
        .await
        .unwrap();
    let rec = o.record();
    assert_eq!(rec.config.model, "cli-model");
    assert_eq!(
        rec.config.sources.get("model").map(String::as_str),
        Some("cli")
    );
    assert_eq!(rec.config.limits.max_tool_iterations, 4);
    assert_eq!(rec.config.limits.llm_timeout_secs, 7);
    assert_eq!(rec.config.limits.timeout_secs, DEFAULT_TIMEOUT_SECS);
    assert_eq!(rec.config.run_logs, RunLogLevel::Warn);
    assert_eq!(rec.config.result_format.as_string(), "result.report");
    assert_eq!(llm.seen()[0].model, "cli-model");
    assert_eq!(
        rec.result.as_ref().unwrap().extracted,
        Some(ExtractedValue::Text { text: "r".into() })
    );
    assert!(rec
        .config
        .sources
        .get("max_tool_iterations")
        .unwrap()
        .ends_with(".llm_context"));
}

#[test]
fn provider_on_behalf_of_survives_the_merge() {
    let env = Env::new();
    env.write(
        "project/src/.llm_context",
        r#"{"provider":{"type":"buckyos","on_behalf_of":{"user_id":"alice","operator_id":"bob","mode":"workspace_owner","run_ref":{"workspace_id":"ws1","run_id":"run1"}}}}"#,
    );
    let merged = merge_config_layers(&load_config_layers(&env.workdir).unwrap()).unwrap();
    let o = merged.provider.on_behalf_of.as_ref().expect("on_behalf_of merged");
    assert_eq!(o.user_id, "alice");
    assert_eq!(o.operator_id.as_deref(), Some("bob"));
    assert_eq!(o.mode, buckyos_api::AiccAttributionMode::WorkspaceOwner);
    assert_eq!(o.run_ref.as_ref().unwrap().run_id.as_deref(), Some("run1"));
    assert!(merged.sources["provider.on_behalf_of"]
        .replace('\\', "/")
        .ends_with("src/.llm_context"));

    // a child layer switching the provider type drops the delegation with the other fields
    env.write(
        "project/.llm_context",
        r#"{"provider":{"type":"buckyos","on_behalf_of":{"user_id":"alice","mode":"current_user"}}}"#,
    );
    env.write(
        "project/src/.llm_context",
        "provider:\n  type: openai\n  api_key_env: K\n",
    );
    let merged = merge_config_layers(&load_config_layers(&env.workdir).unwrap()).unwrap();
    assert_eq!(merged.provider.kind, Some(ProviderKind::Openai));
    assert!(merged.provider.on_behalf_of.is_none());
}

#[test]
fn filesystem_policy_config_precedence_and_validation() {
    let env = Env::new();
    env.write(
        "project/.llm_context",
        "tools:\n  filesystem_policy: unrestricted\nprompt:\n  groups:\n    general:\n      tools:\n        filesystem_policy: workspace\n",
    );
    env.write("project/src/.llm_context", "tools:\n  enabled: true\n");
    let merged = merge_config_layers(&load_config_layers(&env.workdir).unwrap()).unwrap();
    let group = merged.prompt.groups.get("general");
    let (top, sources) = compute_tools_config(&merged, None, None, true);
    assert_eq!(top.filesystem_policy, Some(FilesystemPolicy::Unrestricted));
    assert_eq!(top.enabled, Some(true));
    assert_eq!(
        sources["filesystem_policy"],
        env.project().join(".llm_context").to_str().unwrap()
    );
    let (selected, sources) = compute_tools_config(&merged, group, None, true);
    assert_eq!(
        selected.filesystem_policy,
        Some(FilesystemPolicy::Workspace)
    );
    assert_eq!(sources["filesystem_policy"], "selected group");
    env.write(
        "project/src/.llm_context",
        "prompt:\n  tools:\n    filesystem_policy: unrestricted\n",
    );
    let merged = merge_config_layers(&load_config_layers(&env.workdir).unwrap()).unwrap();
    let (cfg, sources) = compute_tools_config(
        &merged,
        merged.prompt.groups.get("general"),
        Some(false),
        true,
    );
    assert_eq!(cfg.filesystem_policy, Some(FilesystemPolicy::Unrestricted));
    assert_eq!(cfg.enabled, Some(false));
    assert!(sources["filesystem_policy"]
        .replace('\\', "/")
        .ends_with("src/.llm_context"));
    for raw in [
        "tools:\n  filesystem_policy: invalid\n",
        "prompt:\n  tools:\n    filesystem_policy: false\n",
        "prompt:\n  groups:\n    general:\n      tools:\n        filesystem_policy: invalid\n",
    ] {
        let err = parse_llm_context_file(Path::new(".llm_context"), raw).unwrap_err();
        assert!(matches!(err, XllmError::Config { .. }), "{err}");
        assert!(err.to_string().contains("filesystem_policy"), "{err}");
    }
}

#[tokio::test]
async fn filesystem_policy_controls_builtin_paths() {
    for loop_model in [LoopModel::FunctionCall, LoopModel::Behavior] {
        for policy in [None, Some(FilesystemPolicy::Unrestricted)] {
            let env = Env::new();
            env.write("project/fixture.txt", "outside-original");
            let cfg = ToolsConfig {
                enabled: Some(true),
                filesystem_policy: policy,
                tools2actions: Some(loop_model == LoopModel::Behavior),
                ..Default::default()
            };
            let (effective, manager) = build_toolset(
                &cfg,
                BTreeMap::new(),
                loop_model,
                &env.workdir,
                "test-policy",
                &env.deps(ScriptedLlm::new(vec![])),
            )
            .await
            .unwrap();
            assert_eq!(effective.filesystem_policy, policy.unwrap_or_default());
            let unrestricted = policy == Some(FilesystemPolicy::Unrestricted);
            let outside = env.project();
            let calls = [
                ("read_file", json!({"path": outside.join("fixture.txt")})),
                ("read_file", json!({"path": "../fixture.txt"})),
                (
                    "write_file",
                    json!({"path": outside.join("created.txt"), "content": "created"}),
                ),
                (
                    "edit_file",
                    json!({"path": "../fixture.txt", "old_string": "outside-original", "new_string": "outside-edited"}),
                ),
                (
                    TOOL_SHELL,
                    json!({"command": if cfg!(windows) { "[Console]::Write((Get-Location).ProviderPath)" } else { "pwd" }, "cwd": outside}),
                ),
                (
                    TOOL_SHELL,
                    json!({"command": if cfg!(windows) { "[Console]::Write((Get-Location).ProviderPath)" } else { "pwd" }, "cwd": ".."}),
                ),
            ];
            for (i, (name, args)) in calls.into_iter().enumerate() {
                let obs = manager
                    .call_tool_t(AiToolCall {
                        name: name.into(),
                        args: serde_json::from_value(args).unwrap(),
                        call_id: "test-call".into(),
                    })
                    .await
                    .unwrap();
                if unrestricted {
                    let Observation::Success { content, .. } = obs else {
                        panic!("{name}: {obs:?}");
                    };
                    let content = content.as_str().expect("text observation");
                    if name == "read_file" && i == 0 {
                        assert!(content.contains("outside-original"), "{content}");
                    }
                    if name == "read_file" && i == 1 {
                        // The same file spelled another way: one line.
                        assert_eq!(
                            content,
                            "`../fixture.txt` is unchanged; same as the result of call test-call above."
                        );
                    }
                    if name == TOOL_SHELL {
                        assert!(
                            content
                                .replace('\\', "/")
                                .contains(&outside.to_string_lossy().replace('\\', "/")),
                            "{content}"
                        );
                    }
                } else {
                    let Observation::Error { message, .. } = obs else {
                        panic!("{name} escaped workspace: {obs:?}");
                    };
                    assert!(
                        message.contains("policy") || message.contains("workspace scope"),
                        "{message}"
                    );
                }
            }
            assert_eq!(outside.join("created.txt").exists(), unrestricted);
            assert_eq!(
                std::fs::read_to_string(outside.join("fixture.txt")).unwrap(),
                if unrestricted {
                    "outside-edited"
                } else {
                    "outside-original"
                },
            );
            let obs = manager
                .call_tool_t(AiToolCall {
                    name: "write_file".into(),
                    args: serde_json::from_value(
                        json!({"path": "local.txt", "content": "local"}),
                    )
                    .unwrap(),
                    call_id: "local-call".into(),
                })
                .await
                .unwrap();
            assert!(matches!(obs, Observation::Success { .. }), "{obs:?}");
            assert_eq!(
                std::fs::read_to_string(env.workdir.join("local.txt")).unwrap(),
                "local"
            );
            let obs = manager
                .call_tool(
                    exec_call(if cfg!(windows) {
                        "[Console]::Write((Get-Location).ProviderPath)"
                    } else {
                        "pwd"
                    }),
                    ToolCallCtx::noop(),
                )
                .await
                .unwrap();
            let Observation::Success { content, .. } = obs else {
                panic!("{obs:?}")
            };
            let content = content.as_str().expect("text observation");
            assert!(
                content
                    .replace('\\', "/")
                    .contains(&env.workdir.to_string_lossy().replace('\\', "/")),
                "{content}"
            );
        }
    }
}

#[tokio::test]
async fn documented_filesystem_policy_survives_resume() {
    let env = Env::new();
    let doc = include_str!("../../../../product/xllm/PRD.md").replace("\r\n", "\n");
    let template = doc
        .split("#### 4.9.1 ")
        .nth(1)
        .unwrap()
        .split("```yaml\n")
        .nth(1)
        .unwrap()
        .split("```")
        .next()
        .unwrap();
    env.write("project/.llm_context", template);
    let disabled = XllmTask::prepare(
        &env.workdir,
        TaskInput::question("q"),
        TaskOverrides {
            tools: Some(false),
            ..env.overrides()
        },
        &env.deps(ScriptedLlm::new(vec![])),
    )
    .await
    .unwrap();
    assert!(!disabled.tools.enabled);
    assert!(disabled.tools.native.is_empty());
    assert!(disabled.manager.tools.is_empty());
    let llm = ScriptedLlm::new(vec![
        tool_call(
            "write_file",
            json!({"path": "../shared.txt", "content": "before-resume"}),
            "write",
        ),
        Err(LLMComputeError::provider(
            ProviderFailure::Transient,
            "temporary outage",
        )),
    ]);
    let outcome = env
        .run(
            TaskInput::question("edit shared file"),
            env.overrides(),
            llm.clone(),
        )
        .await
        .unwrap();
    assert!(matches!(outcome, RunOutcome::Paused(_)), "{outcome:?}");
    let record = outcome.record();
    assert_eq!(
        record.config.tools.filesystem_policy,
        FilesystemPolicy::Unrestricted
    );
    assert!(system_text(&llm.seen()[0]).contains("may access paths outside"));
    assert_eq!(
        std::fs::read_to_string(env.project().join("shared.txt")).unwrap(),
        "before-resume"
    );
    env.write(
        "project/.llm_context",
        "tools:\n  enabled: true\n  filesystem_policy: workspace\n",
    );
    let llm = ScriptedLlm::new(vec![
        tool_call(
            "edit_file",
            json!({"path": "../shared.txt", "old_string": "before-resume", "new_string": "after-resume"}),
            "edit",
        ),
        tool_call(
            TOOL_SHELL,
            json!({"command": if cfg!(windows) { "[IO.File]::WriteAllText((Join-Path (Get-Location).ProviderPath 'resumed-cwd.txt'), (Get-Location).ProviderPath)" } else { "pwd > resumed-cwd.txt" }, "cwd": ".."}),
            "exec",
        ),
        text("done"),
    ]);
    let ResumeStart::Run(mut run) = XllmRun::resume(
        &env.store(),
        Some(&record.run_id),
        None,
        ResumeLimits::default(),
        env.deps(llm.clone()),
    )
    .await
    .unwrap() else {
        panic!("expected resumable run")
    };
    let outcome = run.execute().await.unwrap();
    assert!(matches!(outcome, RunOutcome::Completed(_)), "{outcome:?}");
    assert_eq!(
        outcome.record().config.tools.filesystem_policy,
        FilesystemPolicy::Unrestricted
    );
    assert_eq!(
        std::fs::read_to_string(env.project().join("shared.txt")).unwrap(),
        "after-resume"
    );
    let cwd = std::fs::read_to_string(env.project().join("resumed-cwd.txt")).unwrap();
    assert_eq!(
        Path::new(cwd.trim()).canonicalize().unwrap(),
        env.project().canonicalize().unwrap()
    );
}

fn exec_manager(workdir: &Path) -> XllmToolManager {
    let mut manager =
        XllmToolManager::new(workdir.to_path_buf(), "run-test", LoopModel::FunctionCall);
    // A budget beyond the timeout: `shell` waits for its command.
    let shell = ShellSettings {
        wait_ms: u64::MAX,
        ..Default::default()
    };
    for t in builtin_bash_group(
        workdir,
        FilesystemPolicy::Workspace,
        None,
        Arc::new(LocalFileBackend),
        &shell,
        ShellRuntimeNote::native(),
        manager.tasks(),
        false,
        ShellExtras::default(),
    ) {
        manager.register(t, "groupname:bash").expect("register");
    }
    manager
}

trait CallT {
    async fn call_tool_t(&self, call: AiToolCall) -> Result<Observation, ToolDispatchError>;
}
impl CallT for XllmToolManager {
    async fn call_tool_t(&self, call: AiToolCall) -> Result<Observation, ToolDispatchError> {
        self.call_tool(call, ToolCallCtx::noop()).await
    }
}

fn exec_call(command: &str) -> AiToolCall {
    AiToolCall {
        name: TOOL_SHELL.to_string(),
        args: HashMap::from([("command".to_string(), Value::String(command.to_string()))]),
        call_id: "c1".to_string(),
    }
}

/// Resume (F12): the call a previous executor may have started is
/// looked up by call id — a `shell` command that recorded its exit
/// answers with that result and does not run again; a tool that is not
/// idempotent answers "result unknown"; an idempotent one runs.
#[tokio::test]
async fn a_recovering_call_is_found_by_call_id_not_replayed() {
    let dir = tempfile::tempdir().unwrap();
    let mut manager = exec_manager(dir.path());
    let run_dir = dir.path().join("runs").join("run-test");
    manager.bind_run_dir("run-test", Some(run_dir.clone()));
    let exec = run_dir.join("exec").join("c1");
    std::fs::create_dir_all(&exec).unwrap();
    std::fs::write(exec.join("command"), "echo done").unwrap();
    std::fs::write(exec.join("stdout"), "done\n").unwrap();
    std::fs::write(exec.join("exit"), "0").unwrap();
    let marker = dir.path().join("ran-again");
    manager.set_recovering("c1", "unknown".into());
    let obs = manager
        .call_tool_t(exec_call(&format!("touch {}", marker.display())))
        .await
        .unwrap();
    let Observation::Success { content, .. } = obs else {
        panic!("{obs:?}")
    };
    assert!(content.as_str().unwrap().contains("exited with code 0"), "{content}");
    assert!(!marker.exists(), "a found call is not run again");

    std::fs::write(dir.path().join("a.txt"), "old").unwrap();
    let edit = AiToolCall {
        name: TOOL_EDIT_FILE.into(),
        args: HashMap::from([
            ("path".to_string(), json!("a.txt")),
            ("old_string".to_string(), json!("old")),
            ("new_string".to_string(), json!("new")),
        ]),
        call_id: "c2".into(),
    };
    manager.set_recovering("c2", "edit_file effect unknown".into());
    let obs = manager.call_tool_t(edit.clone()).await.unwrap();
    assert!(
        matches!(&obs, Observation::Unresolved { effect_unknown: true, reason, .. } if reason == "edit_file effect unknown"),
        "{obs:?}"
    );
    assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "old");
    // Only that one dispatch is answered so; the next is a new call.
    let obs = manager.call_tool_t(edit).await.unwrap();
    assert!(matches!(obs, Observation::Success { .. }), "{obs:?}");

    let read = AiToolCall {
        name: "read_file".into(),
        args: HashMap::from([("path".to_string(), json!("a.txt"))]),
        call_id: "c3".into(),
    };
    manager.set_recovering("c3", "unknown".into());
    let obs = manager.call_tool_t(read).await.unwrap();
    assert!(matches!(obs, Observation::Success { .. }), "idempotent: {obs:?}");
}

struct WaitDeadlines(StdMutex<Vec<u64>>);

#[async_trait]
impl RunningTaskResolver for WaitDeadlines {
    async fn state(&self, _: &str) -> TaskState {
        TaskState::Running {
            brief: "remote job".into(),
            elapsed_ms: 0,
            output_tail: String::new(),
            cancellable: false,
        }
    }

    async fn wait(&self, task_id: &str, until_ms: Option<u64>) -> TaskState {
        self.0.lock().unwrap().push(until_ms.expect("wait deadline"));
        self.state(task_id).await
    }

    async fn cancel(
        &self,
        task_id: &str,
    ) -> Result<TaskState, crate::task_model::CancelUnsupported> {
        Err(crate::task_model::CancelUnsupported {
            task_id: task_id.into(),
        })
    }

    async fn active(&self) -> Vec<crate::task_model::TaskBrief> {
        Vec::new()
    }
}

struct PendingTool;

#[async_trait]
impl AgentTool for PendingTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "pending_tool".into(),
            description: "hands its work to a task".into(),
            args_schema: json!({"type": "object"}),
            output_schema: json!({"type": "object"}),
            usage: None,
        }
    }

    fn calling(&self) -> crate::CallingConventions {
        crate::CallingConventions::ALL
    }

    async fn call(
        &self,
        _: &SessionRuntimeContext,
        args: Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let mut res = AgentToolResult::from_details(json!({}))
            .with_status(AgentToolStatus::Pending)
            .with_task_id("t-remote");
        if let Some(secs) = args.get("check_after").and_then(Value::as_u64) {
            res = res.with_check_after(secs);
        }
        Ok(res)
    }
}

/// `check_after` only shortens the in-call wait: the budget caps a
/// larger one, a smaller one takes effect, none waits the budget.
#[tokio::test]
async fn check_after_takes_the_minimum_with_the_wait_budget() {
    let dir = tempfile::tempdir().unwrap();
    let deadlines = Arc::new(WaitDeadlines(StdMutex::new(Vec::new())));
    let mut manager = XllmToolManager::with_run_binding(
        dir.path().to_path_buf(),
        "run-test",
        LoopModel::FunctionCall,
        new_run_binding_slot(),
        InProcessTaskManager::new(),
        Some(deadlines.clone()),
    );
    manager.set_task_wait_ms(10_000);
    manager
        .register(Arc::new(PendingTool), "name:pending_tool")
        .unwrap();
    for (check_after, expected_ms) in [(Some(60), 10_000), (Some(2), 2_000), (None, 10_000)] {
        let mut args = HashMap::new();
        if let Some(secs) = check_after {
            args.insert("check_after".to_string(), json!(secs));
        }
        let before = crate::now_ms();
        let obs = manager
            .call_tool_t(AiToolCall {
                name: "pending_tool".into(),
                args,
                call_id: "c1".into(),
            })
            .await
            .unwrap();
        let after = crate::now_ms();
        assert!(matches!(obs, Observation::Success { .. }), "{obs:?}");
        let until = deadlines.0.lock().unwrap().pop().unwrap();
        assert!(
            until >= before + expected_ms && until <= after + expected_ms,
            "check_after {check_after:?}: waited {} ms",
            until - before
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn run_deadline_cancels_running_shell_and_kills_it() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("survived");
    let manager = exec_manager(dir.path());
    let ctx = ToolCallCtx {
        abort: llm_context::InferenceAbortToken::noop(),
        deadline_ms: Some(crate::now_ms() + 1000),
        wrap_up: false,
    };
    let started = std::time::Instant::now();
    let obs = manager
        .call_tool(
            exec_call(&format!("sleep 2; touch {}", marker.display())),
            ctx,
        )
        .await
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
    match obs {
        Observation::Cancelled {
            reason,
            effect_unknown,
            ..
        } => {
            assert!(reason.contains("total time limit"), "{reason}");
            assert!(!effect_unknown);
        }
        other => panic!("unexpected {other:?}"),
    }
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert!(!marker.exists(), "cancelled shell kept running");
}

#[tokio::test]
async fn interrupt_cancels_running_shell() {
    let dir = tempfile::tempdir().unwrap();
    let manager = Arc::new(exec_manager(dir.path()));
    let handle = LLMContextInterruptHandle::standalone();
    let ctx = ToolCallCtx {
        abort: handle.token(),
        deadline_ms: None,
        wrap_up: false,
    };
    let m = manager.clone();
    let call = tokio::spawn(async move { m.call_tool(exec_call("sleep 30"), ctx).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    handle.interrupt("test");
    let obs = tokio::time::timeout(Duration::from_secs(5), call)
        .await
        .expect("cancel must be prompt")
        .unwrap()
        .unwrap();
    match obs {
        Observation::Cancelled { reason, .. } => {
            assert!(reason.contains("interrupted"), "{reason}")
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn auto_mode_turns_a_long_command_into_a_task() {
    let dir = tempfile::tempdir().unwrap();
    let mut manager = XllmToolManager::new(
        dir.path().to_path_buf(),
        "run-test",
        LoopModel::FunctionCall,
    );
    let shell = ShellSettings {
        wait_ms: 200,
        ..Default::default()
    };
    for t in builtin_bash_group(
        dir.path(),
        FilesystemPolicy::Workspace,
        None,
        Arc::new(LocalFileBackend),
        &shell,
        ShellRuntimeNote::native(),
        manager.tasks(),
        false,
        ShellExtras::default(),
    ) {
        manager.register(t, "groupname:bash").expect("register");
    }
    for t in task_tools(manager.resolver()) {
        manager.register(t, "groupname:bash").expect("register");
    }
    let obs = manager
        .call_tool(
            exec_call("echo early; sleep 1; echo late"),
            ToolCallCtx::noop(),
        )
        .await
        .unwrap();
    let Observation::Success { content, host, .. } = obs else {
        panic!("{obs:?}")
    };
    let text = content.as_str().unwrap();
    assert!(text.contains("still running"), "{text}");
    assert!(text.contains("early"), "{text}");
    let task_id = ToolResultView::from_host(&host)
        .unwrap()
        .task_id
        .expect("task id");
    assert_eq!(task_id, "local:shell:c1");
    let obs = manager
        .call_tool(
            AiToolCall {
                name: crate::tasks::TOOL_WAIT_TASK.into(),
                args: HashMap::from([
                    ("task_id".to_string(), Value::String(task_id.clone())),
                    ("wait_ms".to_string(), json!(5000)),
                ]),
                call_id: "c2".into(),
            },
            ToolCallCtx::noop(),
        )
        .await
        .unwrap();
    let Observation::Success { content, host, .. } = obs else {
        panic!("{obs:?}")
    };
    // The task's end reads like the call had ended within its wait.
    assert_eq!(content.as_str().unwrap(), "early\nlate\n", "{content}");
    assert_eq!(ToolResultView::from_host(&host).unwrap().return_code, Some(0));
    let dir_obs = manager
        .call_tool(
            AiToolCall {
                name: crate::tasks::TOOL_GET_TASK_STATE.into(),
                args: HashMap::from([("task_id".to_string(), Value::String(task_id))]),
                call_id: "c3".into(),
            },
            ToolCallCtx::noop(),
        )
        .await
        .unwrap();
    assert!(matches!(dir_obs, Observation::Success { .. }));
}

#[cfg(unix)]
#[tokio::test]
async fn bash_core_follows_tasks_through_the_cli_bridge() {
    let env = Env::new();
    let cfg = json!({
        "tools": {
            "enabled": true,
            "tools": [{"groupname": "bash_core"}],
        },
        "runtime": {"task_wait_ms": 200}
    });
    // Without a task command the group keeps the task tools.
    let deps = env.deps(ScriptedLlm::new(vec![]));
    let hosted = XllmTask::prepare_hosted(&env.workdir, &cfg, "s.json", "", &deps)
        .await
        .unwrap();
    let names: Vec<String> = hosted.config.tools.native.iter().map(|t| t.name.clone()).collect();
    assert_eq!(
        names,
        ["read", "write_file", "edit_file", "shell", "wait_task", "get_task_state", "cancel_task"]
    );
    // With one: four tools, and commands reach the run's tasks.
    let mut deps = env.deps(ScriptedLlm::new(vec![]));
    deps.task_cli = Some("agent-session task".into());
    deps.shell_note = Some("PATH provides `agent-session`.".into());
    let hosted = XllmTask::prepare_hosted(&env.workdir, &cfg, "s.json", "", &deps)
        .await
        .unwrap();
    let names: Vec<String> = hosted.config.tools.native.iter().map(|t| t.name.clone()).collect();
    assert_eq!(names, ["read", "write_file", "edit_file", "shell"]);
    let shell = hosted
        .config
        .tools
        .native
        .iter()
        .find(|t| t.name == "shell")
        .unwrap();
    assert!(shell.description.contains("`agent-session task wait <task_id>`"), "{}", shell.description);
    assert!(shell.description.ends_with("PATH provides `agent-session`."), "{}", shell.description);
    assert!(!shell.description.contains("wait_task"), "{}", shell.description);

    let manager = hosted.manager;
    let call = |command: &str, id: &str| AiToolCall {
        name: TOOL_SHELL.into(),
        args: HashMap::from([("command".to_string(), Value::String(command.into()))]),
        call_id: id.into(),
    };
    let obs = manager
        .call_tool(call(&format!("printf %s \"${}\"", crate::task_bridge::ENV_TASK_ENDPOINT), "c0"), ToolCallCtx::noop())
        .await
        .unwrap();
    let Observation::Success { content, .. } = obs else { panic!("{obs:?}") };
    let endpoint = content.as_str().unwrap().lines().last().unwrap_or_default().trim().to_string();
    assert!(endpoint.starts_with('@') || endpoint.starts_with('/'), "{content}");

    let obs = manager
        .call_tool(call("echo early; sleep 1; echo late", "c1"), ToolCallCtx::noop())
        .await
        .unwrap();
    let Observation::Success { content, host, .. } = obs else { panic!("{obs:?}") };
    let text = content.as_str().unwrap();
    assert!(text.contains("it continues as task local:shell:c1"), "{text}");
    assert!(text.contains("<runtime_hints>\n- A task is followed with `agent-session task wait <task_id>"), "{text}");
    let task_id = ToolResultView::from_host(&host).unwrap().task_id.unwrap();
    let req = |op, wait_ms| crate::task_bridge::TaskBridgeRequest {
        op,
        task_id: task_id.clone(),
        wait_ms,
    };
    let running = crate::task_bridge::call(&endpoint, &req(crate::task_bridge::TaskOp::State, None))
        .await
        .unwrap();
    assert_eq!(running.state, "running", "{running:?}");
    assert!(running.text.contains("agent-session task state"), "{}", running.text);
    let done = crate::task_bridge::call(&endpoint, &req(crate::task_bridge::TaskOp::Wait, Some(5000)))
        .await
        .unwrap();
    assert_eq!(done.state, "finished", "{done:?}");
    assert_eq!(done.exit_code(), 0);
    // The very text the task tools return for the same state.
    let state = manager.resolver().state(&task_id).await;
    let Observation::Success { content, .. } =
        crate::task_model::task_state_observation("", &task_id, &state)
    else {
        panic!()
    };
    assert_eq!(done.text, content.as_str().unwrap());
    assert!(done.text.contains("late"), "{}", done.text);
    let unknown = crate::task_bridge::call(
        &endpoint,
        &crate::task_bridge::TaskBridgeRequest {
            op: crate::task_bridge::TaskOp::Cancel,
            task_id: "local:shell:nope".into(),
            wait_ms: None,
        },
    )
    .await
    .unwrap();
    assert_ne!(unknown.exit_code(), 0, "{unknown:?}");
    // The bridge ends with the run's tools.
    drop(manager);
    tokio::task::yield_now().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(crate::task_bridge::call(&endpoint, &req(crate::task_bridge::TaskOp::State, None))
        .await
        .is_err());
}

/// A session host (simple Work Session TODO §3.1 / §3.6 / §3.8): the
/// wait is the runtime's (no `wait_ms`, no `wait_task`), the standard
/// tools take an optional intent, the task followup is said once and a
/// file read again unchanged is one line.
#[cfg(unix)]
#[tokio::test]
async fn session_host_shell_is_followed_by_input() {
    let env = Env::new();
    std::fs::write(env.workdir.join("notes.txt"), "alpha\nbeta\n").unwrap();
    let cfg = json!({
        "tools": { "enabled": true, "tools": [{"groupname": "bash"}] },
        "runtime": {"task_wait_ms": 200}
    });
    let mut deps = env.deps(ScriptedLlm::new(vec![]));
    deps.host_protocol = HostProtocolFlavor::Session {
        intro: "intro".into(),
    };
    let hosted = XllmTask::prepare_hosted(&env.workdir, &cfg, "s.json", "", &deps)
        .await
        .unwrap();
    let names: Vec<String> = hosted.config.tools.native.iter().map(|t| t.name.clone()).collect();
    assert_eq!(
        names,
        ["read_file", "write_file", "edit_file", "shell", "cancel_task"]
    );
    let manager = hosted.manager;
    let specs = manager.list_tool_specs();
    let shell = specs.iter().find(|t| t.name == TOOL_SHELL).unwrap();
    assert!(shell.args_schema["properties"].get("wait_ms").is_none(), "{}", shell.args_schema);
    assert!(!shell.description.contains("wait_ms"), "{}", shell.description);
    assert!(shell.description.contains("comes back to you as input"), "{}", shell.description);
    assert!(shell.args_schema["properties"]["intent"].is_object());
    assert_eq!(shell.args_schema["required"], json!(["command"]));
    let cancel = specs.iter().find(|t| t.name == "cancel_task").unwrap();
    assert!(cancel.args_schema["properties"].get("intent").is_none());

    let call = |command: &str, id: &str, intent: Option<&str>| {
        let mut args = HashMap::from([("command".to_string(), Value::String(command.into()))]);
        if let Some(i) = intent {
            args.insert("intent".to_string(), Value::String(i.into()));
        }
        AiToolCall {
            name: TOOL_SHELL.into(),
            args,
            call_id: id.into(),
        }
    };
    // A model-given wait_ms is not the model's to choose here.
    let mut long = call("sleep 1; echo built", "c1", Some("build it"));
    long.args.insert("wait_ms".into(), json!(5000));
    let obs = manager.call_tool(long, ToolCallCtx::noop()).await.unwrap();
    let Observation::Success { content, host, .. } = obs else { panic!("{obs:?}") };
    let text = content.as_str().unwrap();
    assert!(text.contains("it continues as task local:shell:c1"), "{text}");
    assert!(text.contains("<runtime_hints>") && text.contains("comes back to you as input"), "{text}");
    assert!(!text.contains("wait_task") && !text.contains("task wait"), "{text}");
    assert_eq!(manager.intent_of("c1").as_deref(), Some("build it"));
    assert_eq!(
        ToolResultView::from_host(&host).unwrap().hint_texts().len(),
        1,
        "the hint travels in the envelope too"
    );
    let obs = manager
        .call_tool(call("sleep 1; echo again", "c2", None), ToolCallCtx::noop())
        .await
        .unwrap();
    let Observation::Success { content, .. } = obs else { panic!("{obs:?}") };
    let text = content.as_str().unwrap();
    assert!(text.contains("local:shell:c2") && !text.contains("<runtime_hints>"), "said once: {text}");
    assert!(manager.intent_of("c2").is_none());

    let read = |id: &str| AiToolCall {
        name: crate::TOOL_READ_FILE.into(),
        args: HashMap::from([("path".to_string(), Value::String("notes.txt".into()))]),
        call_id: id.into(),
    };
    let first = manager.call_tool(read("r1"), ToolCallCtx::noop()).await.unwrap();
    let Observation::Success { content, .. } = first else { panic!("{first:?}") };
    assert!(content.as_str().unwrap().contains("beta"), "{content}");
    let again = manager.call_tool(read("r2"), ToolCallCtx::noop()).await.unwrap();
    let Observation::Success { content, .. } = again else { panic!("{again:?}") };
    assert_eq!(
        content.as_str().unwrap(),
        "`notes.txt` is unchanged; same as the result of call r1 above."
    );
    std::fs::write(env.workdir.join("notes.txt"), "alpha\ngamma\n").unwrap();
    let changed = manager.call_tool(read("r3"), ToolCallCtx::noop()).await.unwrap();
    let Observation::Success { content, .. } = changed else { panic!("{changed:?}") };
    assert!(content.as_str().unwrap().contains("gamma"), "{content}");
    // A rewritten history no longer holds the earlier read.
    manager.clear_dedup();
    let after = manager.call_tool(read("r4"), ToolCallCtx::noop()).await.unwrap();
    let Observation::Success { content, .. } = after else { panic!("{after:?}") };
    assert!(content.as_str().unwrap().contains("gamma"), "{content}");
}

#[tokio::test]
async fn failed_exec_observation_carries_output() {
    let dir = tempfile::tempdir().unwrap();
    let manager = exec_manager(dir.path());
    let obs = manager
        .call_tool(
            exec_call(if cfg!(windows) {
                "[Console]::Error.WriteLine('compile error: missing semicolon'); exit 2"
            } else {
                "echo compile error: missing semicolon >&2; exit 2"
            }),
            ToolCallCtx::noop(),
        )
        .await
        .unwrap();
    match obs {
        Observation::Error { message, .. } => {
            assert!(message.starts_with("exit=2"), "{message}");
            assert!(message.contains("missing semicolon"), "{message}");
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn exec_spec_advertises_xllm_limits() {
    let dir = tempfile::tempdir().unwrap();
    let manager = exec_manager(dir.path());
    let spec = manager.tools.get(TOOL_SHELL).unwrap().spec();
    assert_eq!(
        spec.args_schema["properties"]["timeout_ms"]["maximum"],
        EXEC_MAX_TIMEOUT_MS
    );
    assert!(spec
        .description
        .contains("Default timeout 1800s, max 3600s"));
}

fn context_refusal() -> Result<AiResponse, LLMComputeError> {
    Err(LLMComputeError::provider(
        ProviderFailure::ContextLimit,
        "context_length_exceeded",
    ))
}

#[tokio::test]
async fn provider_context_refusal_compacts_and_continues_the_same_run() {
    let env = Env::new();
    let llm = ScriptedLlm::new(vec![
        tool_call(TOOL_SHELL, json!({"command":"echo before-limit"}), "c1"),
        context_refusal(),
        text("done after compaction"),
    ]);
    let overrides = TaskOverrides {
        tools: Some(true),
        ..env.overrides()
    };
    let o = env
        .run(TaskInput::question("run it"), overrides, llm.clone())
        .await
        .unwrap();
    assert!(
        matches!(o, RunOutcome::Completed(_)),
        "{:?}",
        o.record().last_error
    );
    let rec = o.record();
    assert_eq!(rec.compactions, 1);
    let seen = llm.seen();
    assert_eq!(seen.len(), 3);
    // A small history is kept verbatim by the compressor: the retried
    // request carries the same transcript, the tool is not re-run.
    assert_eq!(seen[2].messages, seen[1].messages);
    let snap = env
        .store()
        .get_snapshot(&rec.run_id, rec.latest_snapshot_idx.unwrap())
        .unwrap();
    assert!(snap.state.suspended.is_none());
    assert_eq!(
        snap.request.input, seen[1].messages,
        "the rewrite is the new base"
    );
}

#[tokio::test]
async fn repeated_context_refusals_fail_after_three_compactions() {
    let env = Env::new();
    let llm = ScriptedLlm::new(vec![
        context_refusal(),
        context_refusal(),
        context_refusal(),
        context_refusal(),
    ]);
    let o = env
        .run(TaskInput::question("hello"), env.overrides(), llm.clone())
        .await
        .unwrap();
    assert!(matches!(o, RunOutcome::Failed(_)));
    let rec = o.record();
    assert_eq!(rec.compactions, 3);
    assert_eq!(rec.last_error.as_ref().unwrap().kind, "context_capacity");
    assert_eq!(llm.calls(), 4);
}

#[tokio::test]
async fn a_known_window_never_sends_a_request_that_cannot_fit() {
    let env = Env::new();
    env.write("project/.llm_context", "context_window: 50\n");
    let llm = ScriptedLlm::new(vec![text("never")]);
    let o = env
        .run(TaskInput::question("hello"), env.overrides(), llm.clone())
        .await
        .unwrap();
    assert!(matches!(o, RunOutcome::Failed(_)));
    let rec = o.record();
    assert_eq!(rec.config.limits.context_window_tokens, Some(50));
    assert_eq!(rec.compactions, 3);
    assert_eq!(rec.last_error.as_ref().unwrap().kind, "context_capacity");
    assert_eq!(llm.calls(), 0, "nothing over the window is sent");
}

#[tokio::test]
async fn context_yield_ratio_sets_the_compaction_threshold() {
    for (config, ratio, recorded) in [
        ("context_window: 100000\ncontext_yield_ratio: 0.5\n", 0.5, Some(0.5)),
        ("context_window: 100000\n", DEFAULT_CONTEXT_YIELD_RATIO, None),
    ] {
        let env = Env::new();
        env.write("project/.llm_context", config);
        let llm = ScriptedLlm::new(vec![text("done")]);
        let o = env
            .run(TaskInput::question("hello"), env.overrides(), llm)
            .await
            .unwrap();
        assert!(matches!(o, RunOutcome::Completed(_)), "{:?}", o.record().last_error);
        // Read back from run.json.
        let rec = env.store().read_record(&o.record().run_id).unwrap();
        assert_eq!(rec.config.limits.context_yield_ratio, recorded, "{config}");
        let snap = env
            .store()
            .get_snapshot(&rec.run_id, rec.latest_snapshot_idx.unwrap())
            .unwrap();
        assert_eq!(
            snap.request.budget.context_yield_threshold,
            Some(ContextThreshold::Ratio { value: ratio }),
            "{config}"
        );
    }
    assert_eq!(DEFAULT_CONTEXT_YIELD_RATIO, 0.8);
    // A record written before the key existed: the default ratio.
    let old: RunLimits = serde_json::from_value(json!({
        "max_tool_iterations": 4, "timeout_secs": 60, "llm_timeout_secs": 60,
        "context_window_tokens": 1000
    }))
    .unwrap();
    assert_eq!(old.context_yield_ratio, None);
    assert_eq!(
        context_yield_threshold(&old),
        Some(ContextThreshold::Ratio { value: 0.8 })
    );
    assert!(!serde_json::to_value(&old)
        .unwrap()
        .as_object()
        .unwrap()
        .contains_key("context_yield_ratio"));
}

#[test]
fn compaction_lands_below_the_yield_threshold() {
    let limits = |window: Option<u32>, ratio: Option<f32>| RunLimits {
        max_tokens: None,
        max_tool_iterations: 4,
        timeout_secs: 60,
        llm_timeout_secs: 60,
        context_window_tokens: window,
        context_yield_ratio: ratio,
        max_consecutive_errors: None,
    };
    assert_eq!(compaction_target_tokens(&limits(None, None)), 32_768);
    // 30% of the window, the default cap above it.
    assert_eq!(compaction_target_tokens(&limits(Some(20_000), None)), 6_000);
    assert_eq!(compaction_target_tokens(&limits(Some(400_000), None)), 32_768);
    // Never above half a low yield line.
    assert_eq!(compaction_target_tokens(&limits(Some(20_000), Some(0.5))), 5_000);
    assert_eq!(compaction_target_tokens(&limits(Some(20_000), Some(0.4))), 4_000);
}

#[tokio::test]
async fn max_consecutive_errors_sets_the_error_policy() {
    let path = Path::new(".llm_context");
    let err = parse_llm_context_file(path, "max_consecutive_errors: 0\n").unwrap_err();
    assert!(err.to_string().contains("max_consecutive_errors"), "{err}");
    for (config, cap, recorded) in [("max_consecutive_errors: 6\n", 6, Some(6)), ("model: llm.chat\n", DEFAULT_MAX_CONSECUTIVE_ERRORS, None)] {
        let env = Env::new();
        env.write("project/.llm_context", config);
        let llm = ScriptedLlm::new(vec![text("done")]);
        let o = env.run(TaskInput::question("hello"), env.overrides(), llm).await.unwrap();
        assert!(matches!(o, RunOutcome::Completed(_)), "{:?}", o.record().last_error);
        let rec = env.store().read_record(&o.record().run_id).unwrap();
        assert_eq!(rec.config.limits.max_consecutive_errors, recorded, "{config}");
        let snap = env.store().get_snapshot(&rec.run_id, rec.latest_snapshot_idx.unwrap()).unwrap();
        assert_eq!(snap.request.error_policy.max_consecutive_errors, cap, "{config}");
    }
}

#[test]
fn context_yield_ratio_must_be_in_zero_one() {
    let path = Path::new(".llm_context");
    for raw in [
        "context_yield_ratio: 1.5\n",
        "context_yield_ratio: 0\n",
        "context_yield_ratio: -0.2\n",
        "context_yield_ratio: high\n",
    ] {
        let err = parse_llm_context_file(path, raw).unwrap_err();
        assert!(matches!(err, XllmError::Config { .. }), "{raw}: {err}");
        assert!(err.to_string().contains("context_yield_ratio"), "{err}");
    }
    for (raw, ratio) in [("context_yield_ratio: 1\n", 1.0), ("context_yield_ratio: 0.25\n", 0.25)] {
        let file = parse_llm_context_file(path, raw).unwrap();
        assert_eq!(file.context_yield_ratio, Some(ratio));
    }
}

#[tokio::test]
async fn context_yield_ratio_without_a_window_only_warns() {
    struct Warnings(StdMutex<Vec<String>>);
    impl RunObserver for Warnings {
        fn on_event(&self, _run_id: &str, event: RunEvent) {
            if let RunEvent::Warning(w) = event {
                self.0.lock().unwrap().push(w);
            }
        }
    }
    let env = Env::new();
    env.write("project/.llm_context", "context_yield_ratio: 0.5\n");
    let warnings = Arc::new(Warnings(StdMutex::new(Vec::new())));
    let deps = env
        .deps(ScriptedLlm::new(vec![text("done")]))
        .with_observer(warnings.clone());
    let prepared = XllmTask::prepare(
        &env.workdir,
        TaskInput::question("hello"),
        env.overrides(),
        &deps,
    )
    .await
    .unwrap();
    let mut run = XllmRun::start(prepared, deps).await.unwrap();
    let o = run.execute().await.unwrap();
    assert!(matches!(o, RunOutcome::Completed(_)), "{:?}", o.record().last_error);
    let warnings = warnings.0.lock().unwrap().clone();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("context_yield_ratio"), "{}", warnings[0]);
    assert!(warnings[0].contains("project/.llm_context"), "{}", warnings[0]);
    let rec = o.record();
    let snap = env
        .store()
        .get_snapshot(&rec.run_id, rec.latest_snapshot_idx.unwrap())
        .unwrap();
    assert_eq!(snap.request.budget.context_yield_threshold, None);
    assert_eq!(snap.request.budget.context_window_tokens, None);
}

#[tokio::test]
async fn behavior_context_refusal_rewrites_the_materialized_steps() {
    let env = Env::new();
    env.write(
        "project/.llm_context",
        "loop_model: behavior\nresult_format: result.report\ntools:\n  enabled: true\n  tools2actions: true\n",
    );
    let llm = ScriptedLlm::new(vec![
        text("<response><intent>run</intent><actions><shell><![CDATA[echo behavior-88]]></shell></actions></response>"),
        context_refusal(),
        text("<response><report end=\"true\"><![CDATA[{\"report\":\"ok 88\"}]]></report></response>"),
    ]);
    let o = env
        .run(TaskInput::question("do it"), env.overrides(), llm.clone())
        .await
        .unwrap();
    assert!(
        matches!(o, RunOutcome::Completed(_)),
        "{:?}",
        o.record().last_error
    );
    let rec = o.record();
    assert_eq!(rec.compactions, 1);
    let seen = llm.seen();
    assert_eq!(seen.len(), 3);
    assert_eq!(
        seen[2].messages, seen[1].messages,
        "folded into the input verbatim"
    );
    let snap = env
        .store()
        .get_snapshot(&rec.run_id, rec.latest_snapshot_idx.unwrap())
        .unwrap();
    assert!(snap.state.steps.iter().all(|s| s.meta.step_index >= 1));
    assert_eq!(snap.state.next_step_index, 2, "step numbering continues");
}

#[tokio::test]
async fn resume_takes_over_a_context_limit_snapshot() {
    let env = Env::new();
    let llm = ScriptedLlm::new(vec![Err(LLMComputeError::provider(
        ProviderFailure::Transient,
        "aicc down",
    ))]);
    let o = env
        .run(TaskInput::question("hello"), env.overrides(), llm)
        .await
        .unwrap();
    assert!(matches!(o, RunOutcome::Paused(_)));
    let run_id = o.record().run_id.clone();
    let store = env.store();
    let publish = |snap: &LLMContextSnapshot| {
        let idx = store.put_snapshot(&run_id, snap).unwrap();
        let mut rec = store.read_record(&run_id).unwrap();
        rec.latest_snapshot_idx = Some(idx);
        store.write_record(&rec).unwrap();
    };
    let base = store
        .get_snapshot(&run_id, o.record().latest_snapshot_idx.unwrap())
        .unwrap();

    // Saved at the context limit: compacted, then continued.
    let mut limited = base;
    limited.state.suspended = Some(llm_context::state::Suspension {
        which: llm_context::outcome::ContextLimitKind::ProviderRefused,
        estimated_tokens: None,
        at_ms: now_ms(),
    });
    publish(&limited);
    let llm = ScriptedLlm::new(vec![text("taken over")]);
    let start = XllmRun::resume(
        &store,
        Some(&run_id),
        None,
        ResumeLimits::default(),
        env.deps(llm.clone()),
    )
    .await
    .unwrap();
    let ResumeStart::Run(mut run) = start else {
        panic!("expected run")
    };
    let o = run.execute().await.unwrap();
    assert!(
        matches!(o, RunOutcome::Completed(_)),
        "{:?}",
        o.record().last_error
    );
    assert_eq!(o.record().compactions, 1);
    assert_eq!(llm.calls(), 1);
}

#[tokio::test]
async fn a_failing_compaction_reports_its_error_once() {
    let env = Env::new();
    let llm = ScriptedLlm::new(vec![Err(LLMComputeError::provider(
        ProviderFailure::Transient,
        "aicc down",
    ))]);
    let o = env
        .run(TaskInput::question("hello"), env.overrides(), llm)
        .await
        .unwrap();
    let run_id = o.record().run_id.clone();
    let store = env.store();
    let mut limited = store
        .get_snapshot(&run_id, o.record().latest_snapshot_idx.unwrap())
        .unwrap();
    limited
        .state
        .accumulated
        .push(AiMessage::text(AiRole::User, "material ".repeat(40_000)));
    limited.state.suspended = Some(llm_context::state::Suspension {
        which: llm_context::outcome::ContextLimitKind::ProviderRefused,
        estimated_tokens: None,
        at_ms: now_ms(),
    });
    let idx = store.put_snapshot(&run_id, &limited).unwrap();
    let mut rec = store.read_record(&run_id).unwrap();
    rec.latest_snapshot_idx = Some(idx);
    store.write_record(&rec).unwrap();
    let summarizer = ScriptedLlm::new(vec![Err(LLMComputeError::provider(
        ProviderFailure::Transient,
        "summarizer down",
    ))]);
    let start = XllmRun::resume(
        &store,
        Some(&run_id),
        None,
        ResumeLimits::default(),
        env.deps(summarizer.clone()),
    )
    .await
    .unwrap();
    let ResumeStart::Run(mut run) = start else {
        panic!("expected run")
    };
    let o = run.execute().await.unwrap();
    assert!(matches!(o, RunOutcome::Failed(_)), "{:?}", o.status());
    let err = o.record().last_error.clone().unwrap();
    assert_eq!(err.kind, "context_compaction");
    assert_eq!(
        err.message.matches("context compaction failed").count(),
        1,
        "{}",
        err.message
    );
    assert!(err.message.contains("summarizer down"), "{}", err.message);
    assert_eq!(summarizer.calls(), 1);
}

#[tokio::test]
async fn resume_keeps_the_artifacts_of_earlier_segments() {
    let env = Env::new();
    let overrides = TaskOverrides {
        tools: Some(true),
        ..env.overrides()
    };
    let llm = ScriptedLlm::new(vec![
        tool_call("write_file", json!({"path":"a.txt","content":"a"}), "c1"),
        Err(LLMComputeError::provider(
            ProviderFailure::Transient,
            "aicc down",
        )),
    ]);
    let o = env
        .run(TaskInput::question("write two files"), overrides, llm)
        .await
        .unwrap();
    assert!(matches!(o, RunOutcome::Paused(_)), "{:?}", o.status());
    assert_eq!(o.record().artifacts.len(), 1);
    let llm = ScriptedLlm::new(vec![
        tool_call("write_file", json!({"path":"b.txt","content":"b"}), "c2"),
        text("both written"),
    ]);
    let start = XllmRun::resume(
        &env.store(),
        Some(&o.record().run_id),
        None,
        ResumeLimits::default(),
        env.deps(llm),
    )
    .await
    .unwrap();
    let ResumeStart::Run(mut run) = start else {
        panic!("expected run")
    };
    let done = run.execute().await.unwrap();
    assert!(
        matches!(done, RunOutcome::Completed(_)),
        "{:?}",
        done.status()
    );
    let names: Vec<&str> = done
        .record()
        .artifacts
        .iter()
        .map(|a| a.rsplit('/').next().unwrap())
        .collect();
    assert_eq!(names, ["a.txt", "b.txt"]);
}

#[tokio::test]
async fn host_wrap_up_tools_round_trip_through_the_run_snapshot() {
    // A host-assembled run whose host set wrap-up tools: the persisted
    // request carries them and xllm, resuming the run, honors them.
    let env = Env::new();
    let deps = env.deps(ScriptedLlm::new(vec![]));
    let hosted = XllmTask::prepare_hosted(
        &env.workdir,
        &json!({"tools": {"enabled": true}}),
        "s.json",
        "HOST",
        &deps,
    )
    .await
    .unwrap();
    let mut req = hosted.build_request(
        json!({"kind": "one_shot", "id": "t"}),
        "trace",
        "objective",
        "",
        vec![
            AiMessage::text(AiRole::System, hosted.prompt.system_prompt.clone()),
            AiMessage::text(AiRole::User, "finish up"),
        ],
    );
    assert!(req.tool_policy.wrap_up_tools.is_empty(), "the host's to set");
    req.tool_policy.wrap_up_tools = vec![TOOL_SHELL.into()];
    let mut snap = LLMContextSnapshot {
        state: llm_context::state::LLMContextState::from_request(&req, now_ms()),
        request: req,
    };
    snap.state.tool_iterations_left = 0;

    let store = env.store();
    store.ensure_writable().unwrap();
    let run_id = store.create_run().unwrap();
    let mut rec = hosted.new_record(
        &run_id,
        Some(&env.runs_dir),
        "finish up",
        HostRunInfo {
            assembled_by: "test-host".into(),
            session_id: None,
            runtime_kind: None,
            runtime_id: None,
            env_check: Value::Null,
            extra: Value::Null,
        },
    );
    rec.status = RunStatus::Paused;
    rec.latest_snapshot_idx = Some(store.put_snapshot(&run_id, &snap).unwrap());
    store.write_record(&rec).unwrap();
    let saved = store.get_snapshot(&run_id, rec.latest_snapshot_idx.unwrap()).unwrap();
    assert_eq!(saved.request.tool_policy.wrap_up_tools, [TOOL_SHELL]);
    assert_eq!(saved.request.tool_policy, snap.request.tool_policy);

    let llm = ScriptedLlm::new(vec![
        tool_call(TOOL_SHELL, json!({"command": "echo wrapped"}), "c1"),
        text("done"),
    ]);
    let start = XllmRun::resume(
        &store,
        Some(&run_id),
        None,
        ResumeLimits::default(),
        env.deps(llm.clone()),
    )
    .await
    .unwrap();
    let ResumeStart::Run(mut run) = start else {
        panic!("expected run")
    };
    let o = run.execute().await.unwrap();
    assert!(matches!(o, RunOutcome::Completed(_)), "{:?}", o.record().last_error);
    let seen = llm.seen();
    assert_eq!(seen.len(), 2);
    for req in &seen {
        assert!(req.allow_tool_calls);
        assert_eq!(req.tool_names, [TOOL_SHELL], "only the wrap-up tool");
    }
    let rec = o.record();
    let last = store.get_snapshot(&run_id, rec.latest_snapshot_idx.unwrap()).unwrap();
    assert_eq!(last.state.tool_iterations_left, 0);
    assert_eq!(last.state.wrap_up_rounds_used, 1);
}

/// One-shot HTTP server answering every request with `status` + `body`.
async fn serve_status(status: u16, body: &'static str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = vec![0u8; 65536];
            let _ = sock.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });
    format!("http://{addr}/v1")
}

async fn openai_infer_err(base: String) -> LLMComputeError {
    let client = OpenAiLlmClient::new(Some(base), Some("k".into()), BTreeMap::new()).unwrap();
    client
        .infer(LlmInferenceRequest {
            trace_id: None,
            messages: vec![AiMessage::text(AiRole::User, "hi")],
            model_alias: "m".into(),
            fallbacks: Vec::new(),
            temperature: None,
            max_completion_tokens: None,
            force_json: false,
            json_schema: None,
            provider_options: None,
            disable_capabilities: Vec::new(),
            tool_specs: Vec::new(),
            allow_tool_calls: false,
            route_group: None,
            abort: llm_context::InferenceAbortToken::noop(),
        })
        .await
        .unwrap_err()
}

#[tokio::test]
async fn openai_401_403_are_credential_refusals() {
    for status in [401, 403] {
        let err = openai_infer_err(
            serve_status(status, r#"{"error":{"message":"invalid api key"}}"#).await,
        )
        .await;
        assert!(
            matches!(
                &err,
                LLMComputeError::Provider {
                    failure: ProviderFailure::Refused { code },
                    ..
                } if code == REFUSED_CREDENTIALS
            ),
            "{status}: {err:?}"
        );
    }
}

#[tokio::test]
async fn openai_context_length_code_is_a_structured_context_limit() {
    let infer = openai_infer_err;
    let err = infer(
        serve_status(
            400,
            r#"{"error":{"code":"context_length_exceeded","message":"too long"}}"#,
        )
        .await,
    )
    .await;
    assert!(
        matches!(
            err,
            LLMComputeError::Provider {
                failure: ProviderFailure::ContextLimit,
                ..
            }
        ),
        "{err:?}"
    );
    // A 400 whose text merely mentions the context is not guessed.
    let err = infer(
        serve_status(
            400,
            r#"{"error":{"message":"maximum context length exceeded"}}"#,
        )
        .await,
    )
    .await;
    assert!(
        matches!(
            err,
            LLMComputeError::Provider {
                failure: ProviderFailure::Permanent,
                ..
            }
        ),
        "{err:?}"
    );
}

// ---- prompt mechanics TODO A1, B1–B3, D2, D3 ----------------------

fn call(name: &str, id: &str, args: Value) -> AiToolCall {
    AiToolCall {
        name: name.into(),
        args: serde_json::from_value(args).unwrap(),
        call_id: id.into(),
    }
}

fn text_of(obs: &Observation) -> String {
    match obs {
        Observation::Success { content, .. } => content.as_str().unwrap().to_string(),
        Observation::Error { message, .. } => message.clone(),
        other => panic!("{other:?}"),
    }
}

fn envelope(obs: &Observation) -> ToolResultView {
    match obs {
        Observation::Success { host, .. } | Observation::Error { host, .. } => {
            ToolResultView::from_host(host).expect("envelope")
        }
        other => panic!("{other:?}"),
    }
}

fn within_budget(text: &str) -> bool {
    llm_context::deps::Tokenizer::count_tokens(&llm_context::deps::ByteHeuristicTokenizer, text)
        <= crate::text_budget::RESULT_BUDGET_TOKENS
}

#[derive(Debug)]
struct BigObject;

#[async_trait]
impl crate::read_tool::UrlReader for BigObject {
    async fn read_url(
        &self,
        _ctx: &SessionRuntimeContext,
        url: &str,
        _property: Option<&str>,
    ) -> Result<crate::read_tool::UrlContent, AgentToolError> {
        let text = (1..=20_000)
            .map(|i| format!("row {i}: {}", "v".repeat(40)))
            .collect::<Vec<_>>()
            .join("\n");
        Ok(crate::read_tool::UrlContent {
            text,
            details: json!({"object": url.trim_end_matches('/'), "version": "7"}),
        })
    }
}

fn read_manager(workdir: &Path) -> XllmToolManager {
    let mut manager = exec_manager(workdir);
    let read = crate::read_tool::ReadTool::new(crate::FileToolConfig::new(workdir))
        .with_urls(Some(Arc::new(BigObject)));
    manager.register(Arc::new(read), "test").expect("register read");
    let cfg = crate::FileToolConfig::new(workdir);
    manager
        .register(
            Arc::new(TypedToolHandle::new(crate::GlobTool::new(cfg.clone()).with_max_results(5))),
            "test",
        )
        .expect("register glob");
    manager
        .register(Arc::new(TypedToolHandle::new(crate::GrepTool::new(cfg))), "test")
        .expect("register grep");
    manager
}

#[cfg(unix)]
#[tokio::test]
async fn a_huge_stdout_stays_within_the_budget_and_names_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut manager =
        XllmToolManager::new(dir.path().to_path_buf(), "run-test", LoopModel::FunctionCall);
    let shell = ShellSettings {
        wait_ms: u64::MAX,
        ..Default::default()
    };
    let extras = ShellExtras {
        run: Some(manager.run_binding()),
        ..Default::default()
    };
    let runner = Arc::new(
        crate::llm_bash::LocalProcessBashRunner::new().with_run_binding(manager.run_binding()),
    );
    for t in builtin_bash_group(
        dir.path(),
        FilesystemPolicy::Workspace,
        Some(runner),
        Arc::new(LocalFileBackend),
        &shell,
        ShellRuntimeNote::native(),
        manager.tasks(),
        false,
        extras,
    ) {
        manager.register(t, "groupname:bash").expect("register");
    }
    let runs = dir.path().join("runs");
    manager.bind_run_dir("run-test", Some(runs.join("run-test")));
    let obs = manager
        .call_tool_t(call(
            TOOL_SHELL,
            "big",
            json!({"command": "head -c 300000 /dev/zero | tr '\\0' 'x'; echo; echo END"}),
        ))
        .await
        .unwrap();
    let text = text_of(&obs);
    assert!(within_budget(&text), "{} bytes", text.len());
    let stdout = runs.join("run-test/exec/big/stdout");
    assert!(
        text.contains(&format!("bytes omitted; full stdout: {}]…", stdout.display())),
        "{}",
        &text[15000.min(text.len())..15600.min(text.len())]
    );
    assert!(text.trim_end().ends_with("END"), "the tail is kept");
    assert_eq!(std::fs::metadata(&stdout).unwrap().len(), 300_005);
}

#[tokio::test]
async fn a_one_megabyte_line_is_cut_and_says_how_to_read_on() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("min.js"), "x".repeat(1 << 20)).unwrap();
    let manager = exec_manager(dir.path());
    let obs = manager
        .call_tool_t(call(crate::TOOL_READ_FILE, "r1", json!({"path": "min.js"})))
        .await
        .unwrap();
    let text = text_of(&obs);
    assert!(within_budget(&text), "{} bytes", text.len());
    let tail = &text[text.len() - 400..];
    assert!(text.contains("[line 1 has 1048576 bytes, the first "), "{tail}");
    assert!(text.contains("| cut -b "), "{tail}");
    let summary = envelope(&obs).summary;
    assert!(
        summary.contains("shown lines 1–1 of 1") && summary.contains("line 1 cut at"),
        "{summary}"
    );
}

#[tokio::test]
async fn a_big_object_stays_within_the_budget_and_pages_by_range() {
    let dir = tempfile::tempdir().unwrap();
    let manager = read_manager(dir.path());
    let obs = manager
        .call_tool_t(call(
            crate::TOOL_READ,
            "o1",
            json!({"uri": "https://example.com/big", "property": "rows"}),
        ))
        .await
        .unwrap();
    let text = text_of(&obs);
    assert!(within_budget(&text), "{} bytes", text.len());
    let tail = &text[text.len().saturating_sub(700)..];
    assert!(text.contains("not shown: read again with range=201-400]"), "{tail}");
    assert!(text.contains("same uri (and property)"), "{tail}");
}

#[tokio::test]
async fn truncation_markers_say_what_comes_next_and_the_paging_hint_shows_once() {
    let dir = tempfile::tempdir().unwrap();
    let lines = |n: usize| (1..=n).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
    std::fs::write(dir.path().join("a.txt"), lines(500)).unwrap();
    std::fs::write(dir.path().join("b.txt"), lines(300)).unwrap();
    for i in 0..8 {
        std::fs::write(dir.path().join(format!("f{i}.md")), "needle\n").unwrap();
    }
    let manager = read_manager(dir.path());
    let first = text_of(
        &manager
            .call_tool_t(call(crate::TOOL_READ_FILE, "r1", json!({"path": "a.txt"})))
            .await
            .unwrap(),
    );
    assert!(
        first.contains("[lines 201–500 not shown: read again with range=201-400]"),
        "{first}"
    );
    assert!(
        first.contains("<runtime_hints>") && first.contains("`range` reads any part"),
        "{first}"
    );
    let second = text_of(
        &manager
            .call_tool_t(call(crate::TOOL_READ_FILE, "r2", json!({"path": "b.txt"})))
            .await
            .unwrap(),
    );
    assert!(
        second.contains("[lines 201–300 not shown: read again with range=201-300]"),
        "{second}"
    );
    assert!(!second.contains("<runtime_hints>"), "said once: {second}");
    // A window shown in full that ends before the file does says so.
    let window = text_of(
        &manager
            .call_tool_t(call(crate::TOOL_READ_FILE, "r3", json!({"path": "a.txt", "range": "1-200"})))
            .await
            .unwrap(),
    );
    assert!(
        window.ends_with("\n[shown lines 1–200 of 500; the next lines: range=201-400]"),
        "{}",
        &window[window.len() - 120..]
    );
    let glob = text_of(
        &manager
            .call_tool_t(call(crate::TOOL_GLOB, "g1", json!({"pattern": "*.md"})))
            .await
            .unwrap(),
    );
    assert!(glob.contains("[1–5 of 8 files listed: the next page is offset=5]"), "{glob}");
    let next = text_of(
        &manager
            .call_tool_t(call(crate::TOOL_GLOB, "g2", json!({"pattern": "*.md", "offset": 5})))
            .await
            .unwrap(),
    );
    assert_eq!(next.lines().count(), 3, "{next}");
    if which_rg() {
        let grep = text_of(
            &manager
                .call_tool_t(call(
                    crate::TOOL_GREP,
                    "s1",
                    json!({"pattern": "needle", "head_limit": 3}),
                ))
                .await
                .unwrap(),
        );
        assert!(
            grep.contains("[1–3 of 8 files shown: the next page is offset=3 head_limit=3]"),
            "{grep}"
        );
    }
}

fn which_rg() -> bool {
    std::process::Command::new("rg").arg("--version").output().is_ok()
}

#[tokio::test]
async fn summaries_of_the_builtin_tools_read_on_their_own() {
    let dir = tempfile::tempdir().unwrap();
    let body = (1..=300).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
    std::fs::write(dir.path().join("a.txt"), &body).unwrap();
    let manager = read_manager(dir.path());
    let mut calls = vec![
        call(crate::TOOL_READ_FILE, "1", json!({"path": "a.txt"})),
        call(crate::TOOL_READ, "2", json!({"uri": "a.txt", "range": "10-20"})),
        call(
            crate::TOOL_EDIT_FILE,
            "3",
            json!({"path": "a.txt", "old_string": "line 7\n", "new_string": "line seven\n"}),
        ),
        call(crate::TOOL_WRITE_FILE, "4", json!({"path": "b.txt", "content": "x\ny\n"})),
        call(crate::TOOL_GLOB, "5", json!({"pattern": "*.txt"})),
    ];
    if which_rg() {
        calls.push(call(crate::TOOL_GREP, "6", json!({"pattern": "line", "output_mode": "content"})));
        calls.push(call(crate::TOOL_GREP, "7", json!({"pattern": "line", "output_mode": "count"})));
        calls.push(call(crate::TOOL_GREP, "8", json!({"pattern": "line"})));
    }
    for c in calls {
        let name = c.name.clone();
        let obs = manager.call_tool_t(c).await.unwrap();
        let view = envelope(&obs);
        assert!(!view.summary.contains("```"), "{name}: {}", view.summary);
        assert!(view.summary.lines().count() <= 3, "{name}: {}", view.summary);
        assert!(!view.summary.trim().is_empty(), "{name}");
    }
}

#[tokio::test]
async fn four_spellings_of_one_file_are_one_read() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.rs"), "fn main() {}\n").unwrap();
    let manager = read_manager(dir.path());
    let abs = dir.path().join("a.rs");
    let uris = [
        "a.rs".to_string(),
        "./a.rs".to_string(),
        abs.display().to_string(),
        format!("file://{}", abs.display()),
    ];
    let mut full = 0;
    for (i, uri) in uris.iter().enumerate() {
        let text = text_of(
            &manager
                .call_tool_t(call(crate::TOOL_READ, &format!("r{i}"), json!({"uri": uri})))
                .await
                .unwrap(),
        );
        if text.contains("fn main") {
            full += 1;
        } else {
            assert_eq!(text, format!("`{uri}` is unchanged; same as the result of call r0 above."));
        }
    }
    assert_eq!(full, 1);
}

#[cfg(unix)]
#[tokio::test]
async fn a_command_that_returns_dedup_is_answered_in_one_line_the_second_time() {
    let dir = tempfile::tempdir().unwrap();
    let manager = exec_manager(dir.path());
    let result = json!({
        "agent_tool_protocol": "1",
        "status": "success",
        "summary": "read obj://svc/x",
        "output": "the object",
        "dedup": {"key": "read:obj://svc/x#w::d", "hint": "`obj://svc/x` is unchanged"}
    });
    let command = format!("printf '%s' '{result}'");
    let first = text_of(
        &manager
            .call_tool_t(call(TOOL_SHELL, "s1", json!({"command": command})))
            .await
            .unwrap(),
    );
    assert_eq!(first, "the object");
    let again = text_of(
        &manager
            .call_tool_t(call(TOOL_SHELL, "s2", json!({"command": command})))
            .await
            .unwrap(),
    );
    assert_eq!(again, "`obj://svc/x` is unchanged; same as the result of call s1 above.");
}

#[test]
fn a_result_cut_by_the_budget_is_no_dedup_source() {
    let ledger = MemoryHintLedger::new();
    for id in ["c1", "c2"] {
        let mut r = AgentToolResult::from_details(json!({}))
            .with_output("x".repeat(10_000))
            .with_dedup("read:/a#1-1::d", "`a` is unchanged");
        fit_result_budget(&mut r, 600);
        apply_hints(&mut r, ledger.as_ref(), id);
        let out = r.output.unwrap();
        assert!(out.contains("bytes omitted; narrow the call"), "{id}: {out}");
        assert!(llm_context::deps::Tokenizer::count_tokens(&llm_context::deps::ByteHeuristicTokenizer, &out) <= 600);
    }
    assert!(ledger.keys(HINT_NS_DEDUP).is_empty());
}
