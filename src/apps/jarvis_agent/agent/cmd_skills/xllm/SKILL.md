---
name: xllm
description: Write or debug a model call in a macro or script using `agent_tool xllm`, or have the model search the web. Pass text, files or stdin, return text or structured JSON, and inspect or resume the run.
requires: `agent_tool` on PATH and the session shell's own token (BUCKYOS_APPCLIENT_SESSION_TOKEN, BUCKYOS_APP_ID); models come from the Zone's AICC routes
---
#### Call a model from a macro or script

Use this CLI when the program needs a model step, such as extracting fields from text. It uses the session token or the node session's `.opendan/` token exchange. AI Workspace wish macros use the host's `aiws.ai.complete` or `aiws.llm.map` API. When the Agent itself owns a bounded task, execute and verify it directly in `work_simple` so progress, tool calls and the final report stay in one session. Use `llm_understand_media` for media or PDFs.

```sh
mkdir -p xllm/notes && cd xllm/notes
printf 'runs_dir: ./runs\n' > .llm_context
agent_tool xllm --file notes.txt "List the decisions and open questions"
agent_tool xllm --system "Translate to French. Output the translation." "Welcome home"
agent_tool xllm --output answer.md "Summarize the following material: …"
```

Use a new task directory for this example. Place inputs there or pass their paths. Repeat `--file` in order or pipe text on stdin. The default records under `~/.xllm/runs` are shared across sessions. `.llm_context` is YAML merged from parents to the working directory; setting it at the session root also affects `llm_understand_media`. See `agent_tool xllm --help` and `agent_tool xllm status --format json` for installed flags and effective config.

#### Structured output

`--json` requests a JSON object by default. Put `json_schema` in `.llm_context` for a provider-enforced schema. On a strict OpenAI route include every property in `required`, allow `null` for missing values and set `additionalProperties: false`.

```yaml
json_schema:
  type: object
  properties: { name: {type: string}, age: {type: [integer, "null"]} }
  required: [name, age]
  additionalProperties: false
```

`--format json` wraps the CLI result with `run_id`, `status`, `answer`, `usage`, `error`, `response_model` and `resume_command`; it can be combined with `--json`. `--result-format result.a.b` selects a JSON/XML field. Set `--model` to a Zone usecase (default `llm.chat`) or an exact `model[:variant]@provider`, and check the actual `response_model`. Choose the usecase by the purpose of the step; a usecase's limits are part of its purpose:
- `llm.swift`: a quick one-shot judgment or classification; thinking off or low.
- `llm.summarize`: condense or extract from a text; small models, local first.
- `llm.translate`: translate a text.
- `llm.write`: draft or polish text for people; no web search.
- `llm.code`: write or explain code; no web search.
- `llm.explore`: look one thing up on the web.
- `llm.research`: study a subject on the web in depth; flagship models, costly.
- `llm.vision`: a question about an image.
- `llm.chat` (default): anything else; may search the web.

Media files and PDFs go to `llm_understand_media`. AICC requires vision for every image sent to a model, including images in conversation history and tool results. This applies to exact models and fallbacks too. A text reference alone does not require vision. If no permitted model can read the images, report the failure. `llm.plan` belongs to plan sessions, `llm.compose` to `video_edit`: it writes a score, not sound. `buckyos ai routing` shows the model each usecase uses in this Zone.

#### Web search

`--web-search` lets the model use its Provider's own web search (AICC only; it also keeps search on under `--json`). Source URLs come back only in the answer: the model is told to give the full URL of every page it relies on, so ask for them in the shape you need. Open a URL before relying on it, for example with `site capture <url>`.

```sh
agent_tool xllm --web-search "Search the web for this week's reports on <topic>. List at most 5 pages, one per line: URL, title, why it matters."
```

It works on `llm.chat` (default), `llm.explore`, `llm.research`, `llm.vision` and exact models; the other usecases have no web search by design (`llm.code`, `llm.write` work from the text they are given), and the flag leaves them off. A step that needs the web uses one of these four. The model must declare web search and the Provider must support it. Some DeepSeek models declare it, but V4.1 Flash 1214 does not. Supported protocols include OpenAI Responses (OpenAI, SN, Bailian), OpenRouter Responses, Gemini, Claude Messages and another Zone's AICC. Chat Completions endpoints do not, and the DeepSeek, Doubao and MiniMax Providers and some SN models turn it off. None is tested against a real Provider yet. `buckyos ai routing` shows which model a route uses; xllm asks that model. When that model cannot search, the run exits 1 with `last_error.kind` `unsupported_operation` and ``web search unavailable: `llm.chat` uses `<model>` …``. An exact model fails with `no_candidate_model` (`required_feature_missing`). AICC never switches to a model that can search. When the model of one of those four cannot search, or its search finds nothing, open a search engine's result page with `agent-browser` (`browser` skill).

#### Bounded tool work

`agent_tool xllm --tools --max-tool-iterations 4 --timeout 300 "Inspect the files here and summarize them"` enables file tools and shell. By default files stay in the work directory. Shell commands have the agent's permissions. Run one tool-enabled job per work directory and avoid nesting. If a shell call outlives its wait, follow its task to `<<task_result>>`. For the native desktop `computer` tool, Agent Daemon executor, loop choices and limits, read `$OPENDAN_AGENT_ROOT/cmd_skills/xllm/references/tools.md`.

#### Check and recover

Inspect `agent_tool xllm status --run <id>`, read the answer, check extracted values against the input, and open generated files. A completed run can exhaust its tool budget or invent a schema value. Attach verified output paths in the Work report. The run's artifact count covers writes through file tools.

Use `agent_tool xllm list` and `agent_tool xllm result --run <id> --result-format raw` to find runs and re-export answers without another call. Exit 1 is terminal, 2 usage/config/busy, 3 paused, 4 interrupted, 5 output write failure, 6 extraction/JSON failure. AICC refusals (`no_candidate_model`, `unsupported_operation`, `policy_denied`, quota and Credit) end the run with exit 1 even when marked retriable: `status` shows the code as `last_error.kind` and what to fix as `condition`; AICC never switches models for you. For 3/4 inspect the original task and any tool side effects before using the printed resume command. For routing, quota, gateway timeouts, result recovery and resume options, read `$OPENDAN_AGENT_ROOT/cmd_skills/xllm/references/runs.md`.
