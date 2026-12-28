<!-- source: doc/zh_CN/xllm-llm-context.md blob: 29602717ecf83ae7de3b0374038fa65bcc7e9ac2 -->
# xllm: LLM context

This article covers how BuckyOS makes a model call: which parts the xllm layer is made of and how it relates to AICC, and its core abstraction, the LLM context. It explains how the input of a call is built from templates and data, how tools are called, how structured results are constrained, and what happens when the budget or the context window is not enough. It is written for contributors who want to understand how Agents work, and for developers who want to call models from their own programs or web pages. After reading it, you should be able to read an Agent's behavior configuration and a `.llm_context` configuration, and know what the model finally receives.

## What xllm is

xllm is the LLM call and context construction layer of BuckyOS. It sits between AICC and the Agent:

- Below it is AICC (AI Compute Center), the Zone's single entry point for AI calls, which handles model routing, providers and billing. AICC only deals with "one inference request goes in, one reply comes out".
- Above it is the Agent. An Agent has a long-term identity, sessions, memory and goals, and is run by OpenDAN (see [xllm: Agent Runtime](xllm-agent-runtime.md)).

The missing layer in between takes the material of a task and assembles it into a prompt, has the model infer, call tools, read the tool results and infer again, until it hands over a result. If it is interrupted along the way, if the process crashes, or if the context no longer fits, it can continue from the saved progress. xllm provides this layer. It does not manage sessions, identity or long-term state; the host that calls it is responsible for those.

xllm has two implementations, in Rust and TypeScript, with the same semantics:

| Part | Location | What it does |
| --- | --- | --- |
| `llm_context` | `src/frame/llm_context/` | The LLM context itself: the loop of one bounded execution, suspension and resumption, snapshots |
| Runtime layer of `agent_tool` | `src/frame/agent_tool/src/` | Template engine, tools and result format, long tasks, the XML behavior protocol, execution environments (`runtime/`), the xllm SDK (`xllm.rs`) |
| xllm command line | `src/frame/agent_tool/src/run_local_llm.rs` | `agent_tool xllm`: the command-line entry point for one-off tasks |
| TypeScript version | `src/xllm/` in the `buckyos-websdk` repository | `buckyos/xllm`: the same task semantics, runs in browsers, Node and Deno |

Three kinds of hosts use xllm:

1. OpenDAN's Agent Session (`libopendan`). Each stretch of inference of each session is one xllm "host-assembled run": the session decides the prompt and the input, and xllm executes.
2. The command line `agent_tool xllm`. A one-off task tool for scripts and programmers: each run starts from a clean context, outputs its result when done, and exits.
3. Web pages and Deno programs, through `buckyos/xllm` in the websdk.

### Relation to AICC

xllm calls models through provider adapters. The default provider type is `buckyos`, which goes through the AICC of the local Zone:

- When the model is given as a logical name (such as `llm.chat` or `llm.vision`), the request goes to AICC's `helper.llm_chat`, and AICC chooses the actual model from its routing table.
- When the model is given as an exact selector (`model@provider` or `model:variant@provider`), the request goes to `chat.completions.create`, and AICC does no logical routing.

The other provider type is `openai`, which connects directly to any OpenAI-compatible interface without going through BuckyOS. This lets xllm work on machines that have no Zone.

xllm does not retry model requests inside the loop, and does not switch models automatically. When the model service is temporarily unavailable, the run stops at a position from which it can be resumed: a command-line run ends as "paused" (exit code 3) and can later be continued with `--resume`; an Agent Session infers again automatically after a back-off handled by the session layer (see [xllm: Agent Runtime](xllm-agent-runtime.md)). A request that AICC refuses with a structured error code (usage quota used up, insufficient credits, resource not allowed) becomes a failure as is, and is handed to the host to tell the user.

The TypeScript version copies the Rust names and JSON fields: run records, snapshots and protocol versions are the same (currently RunRecord version 7, snapshot version 6, runtime protocol `xllm/2`). The consistency of the two sides is checked by a set of shared test vectors (Rust's `xllm_vectors` generates and checks them, and the websdk consumes the same vectors).

## Why an LLM context layer is needed

Model calls in the industry usually come at two granularities:

- `llm.complete(prompt) → text`: too low. Every caller has to assemble prompts, run the tool loop and manage budgets and retries on its own, which amounts to rewriting a small Agent runtime in every place.
- `agent.sendMsg(session, msg)`: too heavy. Using it brings in long-term sessions, a behavior state machine, memory and containers, all of which a caller has to accept even if it only wants to "run a model once with a few tools".

The LLM context is the layer in between: an LLM execution unit at the granularity of a process. It can be understood through operating system processes:

| Operating system | LLM context |
| --- | --- |
| Process control block | `LLMContext`: the request, the running state, the dependencies |
| Registers and stack | `LLMContextState`: the serializable running state, saved as snapshots |
| Voluntary yield | `ContextLimitReached`: the context is about to stop fitting, waiting for the host to rewrite the history |
| External interrupt | Interrupt: preempts the inference or tool in progress from outside |
| Resuming execution | `LLMContext::resume(snapshot, fill, deps)` |
| Being killed | `BudgetExhausted`: tokens, time or the tool count ran out |
| Exit | `Done`, `Error` |

One LLM context corresponds to "one intelligent task". It is short-lived and is not the whole conversation of an Agent.

### The thin-waist principle

`llm_context` is deliberately kept thin. A field enters its public types only if it meets two conditions: it is equally natural whether the scheduler is an Agent, a workflow, a one-off script or an evaluation program; and it is equally natural whichever model vendor or local model is underneath. Anything that does not meet both goes to the layer above (the host) or the layer below (provider adapters, tool implementations). So `llm_context` does only one thing: it runs the loop. It infers, dispatches tool calls, pairs the results back into the history, decides where to stop and how to continue, and when to save snapshots. Tools, the result format, long tasks, templates and the XML protocol are in the Runtime layer of `agent_tool`; sessions, turns, input and sub sessions are in the host.

Another constraint is that "nothing waits inside the loop". Long tasks handed off by tools, sub-contexts and the user's answers are not waited for inside the loop: a run first stops at a clean boundary, the host follows up outside the loop, and the result comes back as new input.

## What the input of a call consists of

The immutable input of a run is the `LLMContextRequest`:

| Field | Meaning |
| --- | --- |
| `input` | The fully expanded message list (system, history, this round's input); the message type is AICC's `AiMessage` |
| `model_policy` | Model, temperature, the token limit of a single reply |
| `tool_policy` | Which tools are offered, the tool iteration allowance, the maximum number of calls per round |
| `output` | Whether the reply is plain text or must match a JSON Schema |
| `budget` | Limits on tokens, time and cost, the context window and the yield threshold |
| `error_policy` | How many consecutive errors before giving up |

Note that by the time it enters the LLM context, `input` is already concrete messages. Template expansion, memory injection and manual assembly all happen in the host. The LLM context itself materializes only one thing: the step history of the behavior loop (see below). So the answer to "what does the model receive" lies in the host's assembly logic. The next sections look at the two kinds of hosts: the Agent Session and the xllm command line.

## The context of an Agent Session

An Agent Session (session) is the execution unit in which an Agent handles one thing; see [Agent Session: processes in the AI OS](agent-session.md). Each stretch of a session's inference is assembled by the `SessionAssembler` of `libopendan` (`src/frame/lib_opendan/src/runner/assembler.rs`), in three blocks.

### system: a stable prefix

The system of a session that is not a UI session is made of the following parts, in a fixed order. The first two parts cannot be replaced by the application's prompts:

1. Identity: `role.md` in the Agent's root directory, the owner's additions, and `self.md`.
2. Constraints that cannot be overridden: on whose behalf this session works, where its permissions come from (from identity, not from text in the conversation), and so on.
3. The application's system prompt (`prompt.system` in the session configuration).
4. Initial context material (`prompt.context`).
5. Goal and end conditions.
6. The command manuals frozen into the session (`## Commands`), that is, the skills this session uses; see [xllm: cmd_skills](xllm-cmd-skills.md).

The order for a UI session, which talks with the user, differs slightly: the session's design intent comes right after the constraints, the application prompt has no heading, and `## Commands` is again last.

After that, xllm appends a few more parts to the host's text: `capabilities` (the tools or actions actually available in this run), `cmd_manual` (the shell command manual) and `runtime_protocol` (the agreed reply format). The host can turn some of them off, for example in a UI session that already spells out its constraints and reply format.

Values that change every time, such as the time, the active sessions and memory hints, are never put in the system; they go only into input batches. The reason is the provider's prefix cache: only when the system and the history summary stay unchanged can the cache hit, which brings down the cost and latency of long conversations.

### History

A session's history is kept in its worklog. Each time a run is built, `runner/history.rs` rebuilds it into a sequence of messages: user input, assistant replies with their tool calls and results, and the steps of the behavior loop. In a continuous conversation with the user, as long as there has been no compression, a new run reuses the previous run's raw message list as is, without rewriting it, to keep the prefix unchanged.

When the history exceeds its budget, it is compressed with `llm_compress` from `agent_tool`: the beginning is kept (the first input and the first round of inference), the middle is replaced by one `<history_summary>` summary message, and recent rounds are kept as they are. Older tool results are replaced by their summaries or titles. If the model call for the summary fails, only the older tool results are shortened, to get by this time.

### Input batches

The input a session receives from messages, events and other sources is rendered, one batch at a time, into a user message of the form `<session_input hook="…" time="…">…</session_input>`. It may contain:

- new messages and events;
- `<runtime>`: which machine and which workspace this session works on;
- changes to the TodoList, memory hints, other sessions that are running;
- handover information: the task given when another behavior called this one, or the result handed back by a child behavior.

`hook` says at which moment the batch was delivered: `on_init` (the session starts), `on_input` (ordinary input), `on_context_switch` (a behavior switch).

A UI session, which talks with the user, uses a format closer to chat. In a one-to-one chat, the user's message is just its plain text, and events go into an `<<inputs>>` block. In a group chat, each input is an element that carries its speaker.

### Step history of the behavior loop

A behavior is the configuration that decides how a session reasons at a given stage, written in `behaviors/<name>.toml` in the Agent's root directory. A behavior can choose one of two loops (see "Tool calls" below); one of them is called the behavior loop. With the behavior loop, the decision and the action results of each step are kept, and before the next inference `XmlStepRenderer` renders them: the steps of the current behavior are rendered as "the assistant's decision + `<<last_step_action_results>>` action results", and steps inherited from other behaviors go into `<<step_history>>`. This is the only part that the LLM context itself is responsible for materializing.

## The context of the xllm command line

A one-off task has no session. Its context is decided by the directory configuration `.llm_context`.

xllm looks for `.llm_context` (YAML) starting from the working directory and going up level by level, and merges the files in order from the farthest parent directory to the current directory: scalars override, prompt groups are merged by name. The final order of precedence is: default values, the merged file configuration, the selected prompt group, command-line arguments; the command line has the highest precedence.

The system is made of numbered sections, joined in ascending order of number, each starting with `## <name>`. Some numbers have fixed aliases:

| Alias | Number | Use |
| --- | --- | --- |
| `role` | 10 | Role and responsibilities |
| `contexts` / `env` | 20 | Context and environment; the system adds the execution environment information that the template does not reference |
| `rules` | 30 | Rules of conduct; the system attaches the tools actually available |
| `cmd_manual` | 40 | The shell command manual; appears only when the shell is enabled |
| `output_format` | 100 | Requirements for the final output |

Other numbers (such as `"25"`) insert your own section between two of these. The last section is always `## runtime_protocol`: the reply convention the loop depends on, managed by the system and not replaceable. You can also write `prompt.mode: custom` and write the whole business prompt yourself in `prompt.system` (then `select` and `sections` can no longer be used); the system appends only `capabilities` (which includes the command manual when the shell is enabled) and `runtime_protocol`.

The user messages are, in order: the task (given on the command line > the group's default > standard input), attachments (text attachments wrapped in `<material name="…">`, images as image blocks), and material piped in. When `file_model` is configured, images are first analyzed by the file model, and the main model receives the analysis text.

A minimal example:

```yaml
# project/.llm_context
provider:
  type: buckyos
model: llm.chat
prompt:
  groups:
    triage:
      default_user: Find the first error that appears in the input material and explain its cause in one sentence.
      sections:
        role:
          text: You are an assistant that analyzes build logs.
        contexts:
          text: The current time is {{runtime.current_time}} and the working directory is {{runtime.cwd}}.
  select: triage
```

Running `cat build.log | agent_tool xllm` in `project/` executes the default task of the `triage` group, with the log passed in as material. The system the model receives is, in order, `## role`, `## contexts`, `## rules`, `## runtime_protocol`. This example needs no tools: tools are off by default, and the model infers only once. To let it read files and run commands, write `tools: true` in the configuration, or add `--tools` on the command line.

## Template syntax

BuckyOS has two sets of prompt templates. They are used in different places and follow different rules.

### Behavior templates: `PromptRenderEngine`

An Agent's behavior prompts are rendered by `agent_tool::prompt_engine::PromptRenderEngine`. It is a general-purpose text template engine. It does not know Agent concepts such as sessions or workspaces; all data is computed by the host and passed in as variables.

Before rendering, when `libopendan` loads a behavior file, it first expands the `__INCLUDE(path)__` directives in it: each is replaced by the content of that file. The path is relative to the file that contains the directive, inclusion can be nested (up to 8 levels), and if the file does not exist, loading the behavior fails. This step only concatenates text and is used to share rule fragments (`.inc` files) among several behaviors. The four templates `system`, `on_init`, `on_input` and `on_context_switch` are expanded; `goal_activation` is not.

The engine renders in two steps. The first step handles four directives:

| Directive | Effect |
| --- | --- |
| `__INCLUDE(path)__` | Inserts a file. The path must be inside the allowlist of root directories given by the host; a relative path is resolved from the directory of the current template; the inserted content goes through the engine again. When behavior templates are rendered, no root directory is given, so this directive has no effect; behaviors rely on the expansion at load time described above |
| `__ENV($expr)__` | Inserts a value; `expr` can be a dotted path (such as `$owner.name`) |
| `__VAR(name, $expr)__` | Registers a variable for later use as `{{ name }}` |
| `__EXEC(cmd)__` | Runs a command and inserts its output. Off by default; not enabled for an Agent's behavior templates |

The second step renders with the upon template syntax: `{{ name }}` inserts a variable, `{% if %}` and `{% for %}` provide conditions and loops, and `{{ x | filter }}` applies a filter. The available filters are `xml`, `attr` (XML escaping), `json` (compact JSON), `truncate`, `oneline`, `quote`, `join`, `default`, `time` and `render_format`. To output a literal `{{`, write `\{{`.

When an object is put into a template directly, the engine does not insert the whole JSON. Instead it writes at most two lines of readable text from the object's own fields: the first line takes the first non-empty one of `title`, `name` and `subject`; the second line takes the first non-empty one of `summary`, `description` and `status`, written as `<field>: <value>`. A host can register a dedicated format for a kind of value; for example, `libopendan` registers `message.xml`, `event.xml` and `attachments.list` for messages, events and attachment lists. Only when no readable field can be found does the engine fall back to compact JSON, and it records a warning. If you want JSON, write `| json` explicitly.

A variable that cannot be resolved renders as an empty string and is counted as a warning. When `__ENV__`, `__INCLUDE__` or `__EXEC__` fails, a `<!-- … failed: … -->` comment is left in its place and counted, and the host decides what to do. If the template itself has a syntax error, the whole rendering fails, and the batch of input stays in the queue without being consumed. Inserted objects and arrays are subject to a budget of 16K tokens; beyond it, the head and the tail are kept and the middle states how much was left out. The whole output is at most 256 KiB.

The following templates can be written in a behavior's TOML:

- `[prompt] system`: this behavior's own system template, with the variables `identity`, `behavior`, `session` and `workspace.id`;
- `[prompt] on_init`, `on_input`, `on_context_switch`: input templates for those moments, with the variables `input` (this batch of input), `session`, `runtime`, `handover` (the handover), `hints` (memory hints), `builtin` (the full output of the built-in template) and others;
- `[prompt] goal_activation`: the Goal header template of a Goal session, with the variable `goal`.

When no template is configured, the host concatenates directly, without going through the engine. Below is a fragment of Jarvis's `analyze_intent` behavior: at load time it merges in two shared rule files, and it puts the task handed over by the caller at the end.

```toml
[prompt]
on_context_switch = """
<intent_analysis>
...
__INCLUDE(work_request_rule.inc)__

__INCLUDE(skill_select_rule.inc)__
...
Request: {{handover.sub_task.task}}
</intent_analysis>
"""
```

### xllm section templates

The section text of `.llm_context`, and the system text that a host hands to xllm, support only two kinds of placeholders: `{{runtime.<key>}}` (execution environment information, such as `id`, `kind`, `os`, `arch`, `hostname`, `shell`, `cwd`, `current_time` and `timezone`) and `{{env.<name>}}` (environment variables). System text handed over by a host cannot use `current_time` or `timezone`: values that change are not put in the system. Substituted values are not interpreted again recursively, and `\{{` outputs a literal `{{`. Unlike behavior templates, the rules here are strict: referencing a variable that does not exist is an error before any model request is sent. The rendered result and the variables it used are saved with the run and reused on resumption, without rendering again.

## Tool calls

### Two loops

The LLM context supports two loops, chosen by `loop_model` (`[prompt] mode` in a behavior's configuration):

- `function_call` (the default): uses the model's native tool calls. In one reply, the model can request a batch of tools; the results are paired back as tool messages, and the model infers again, until a reply calls no more tools. That reply is the result.
- `behavior`: uses the XML behavior protocol. At each step the model replies with one `<response>` document containing `<observation>`, `<intent>`, `<actions>` (the actions to execute, executed in order) and `<report>`. `<report end="true">` means the complete final result is handed over. A reply that has no actions and neither ends nor hands over is a "yield": the run stops and waits for new input. Action results come back as the input of the next step.

The behavior loop suits scenarios that need decisions over several steps and behavior switches between steps. Each of its steps keeps only the decision and the action results; the native tool messages inside a step no longer appear in later prompts, so the history is more compact. In the behavior loop, `tools2actions` can turn tools as a whole into actions.

### Where tools come from

- Built-in tool groups: `bash` (`read_file`, `write_file`, `edit_file`, `shell`) and `bash_core` (`read`, `write_file`, `edit_file`, `shell`; `read` can also read `cyfile:` objects). `shell` uses Bash on Linux and macOS and PowerShell on Windows, and its description text is generated for the actual shell.
- MCP services.
- Named tools registered by the host. In an Agent Session, a behavior with a `[tool]` declaration is also offered to the caller as a tool; calling it runs that behavior in a sub-context.

Tools are off by default: `tools.enabled` in `.llm_context` defaults to `false`, and when tools are off the model infers only once. The Jarvis template turns tools on in its base configuration, because an Agent gets things done mainly with command-line tools (see [xllm: Agent Runtime](xllm-agent-runtime.md)).

### Dispatch and results

A batch of calls is dispatched one by one in the order the model gave, and a snapshot is saved before each call. In a native tool batch, all calls are dispatched, business errors do not interrupt the batch, and the model sees the results of the whole batch at once. The actions of the behavior loop stop at the first failure, and the rest are recorded as not executed.

The result of each call is one of four: success, error, cancelled, result unknown. "Result unknown" is used when a batch was interrupted or during crash recovery: the call may have started, and its side effects cannot be confirmed.

Tool results have size limits: a single result is truncated to a budget of 16K tokens, keeping the head and the tail and stating how much was left out. The output of `shell` keeps 60 KiB (the first quarter and the last three quarters, because errors mostly appear at the end), and the full command, output and exit code are written in the execution directory of the run directory.

### Long tasks do not wait in the loop

If a tool has not finished within a wait budget (25 seconds by default, configurable, at most 30 minutes), it turns into a task and immediately returns "task X is still running". Who follows it up depends on the host:

- in xllm's own run: the model follows up with `wait_task`, `get_task_state` and `cancel_task`;
- in an Agent Session: the session follows up outside the loop; when the task ends, the result comes back to the same run as new input in `<<task_result …>>`, and the model does not have to wait.

Asking the user a question is also a task: the call returns right after the question is asked, and the user's answer is the result of this task.

### After a crash

Because a snapshot is saved before every call, recovery finds the first call that has no result and dispatches it again with the same `call_id`. The dispatcher first looks for the earlier work by `call_id`: if a `shell` command has already finished, its result is used directly; tools declared idempotent are executed again; other tools answer "result unknown" and leave the judgment to the model. The system does not check or stop old processes, and does not blindly replay calls that have side effects.

## Structured results

When a machine needs to read the result, the final reply can be required to be a JSON value.

- In `.llm_context`, write `json: true` or `json_schema: {…}`; on the command line, write `--json`.
- In a behavior, write `[reply] schema = '''…'''` (only for the function_call loop). The `analyze_intent` above uses it to define the shape of the intent analysis result.

The constraint has two levels. The main path is the provider's native structured output: the schema is handed to AICC, which maps it to the corresponding parameters of each vendor's models. The fallback is the LLM context's own "reply contract": the final reply must parse as JSON (one level of Markdown code fence is tolerated), match the common subset of the schema (`type`, `enum`, `properties`, `required`, `items`, length and value ranges, `anyOf`/`oneOf`/`allOf` and so on), and pass the host's own checks (for example "this session really was created", which a schema cannot express). When the reply does not satisfy these, the failed reply stays in the history, a correction message stating the reason is appended, and the model answers again. A host-assembled run allows one correction; if the reply still does not satisfy the contract, the original text and the reason are handed back to the host.

The xllm command line can also take part of a structured reply as its output: `--result-format result.report` takes the `report` field under the root node, and `raw` keeps the original text. `--format json` wraps the whole execution result (status, answer, artifacts, usage, resume command) as JSON output, for scripts to process.

## Budgets and truncation

### How a run ends

A `run()` returns one of six outcomes, in two groups:

| Outcome | Group | Meaning |
| --- | --- | --- |
| `Done` | Terminal | Stopped at a clean boundary: a final reply, an end report, a handover or a yield |
| `Error` | Terminal | An error occurred |
| `BudgetExhausted` | Terminal | The budget ran out |
| `ContextLimitReached` | Suspended | The request to be sent does not fit; resumes after the host rewrites the history |
| `Interrupted` | Suspended | Interrupted from outside; resumes from the snapshot taken before the interruption |
| `Settled` | Suspended | Ended smoothly: no new inference or call is started, all calls are paired, and appending input is enough to continue |

`Done` only says that the run stopped at a clean boundary, not that the task is complete. Whether a piece of work is complete is for the host to interpret.

### Budgets

- The tool iteration allowance `max_tool_iterations` (8 by default): one batch of native tool calls, or one step with actions in the behavior loop, counts as one iteration. It is not a count of inferences: a final answer that calls no tool and parsing corrections do not use the allowance. Once the allowance is used up, the model can still give a final answer; if it asks for tools again, the run ends with `BudgetExhausted`. The host can name "wrap-up tools" (such as submitting a report or asking the user a question); once the allowance is used up, only these are offered, for at most two more batches.
- Calls per round `max_calls_per_round`: the maximum number of native tool calls one reply can request; the host uses 16.
- Tokens, time, cost: `max_total_tokens`, `max_completion_tokens`, `max_wallclock_ms`, `max_cost_units`. These are red lines; crossing one ends the run.
- Consecutive errors: errors the model can correct itself (such as wrong tool arguments or a reply that fails to parse) are written back to the history as feedback; by default, at most 3 consecutive feedbacks are given, and the 4th consecutive error ends the run with `Error`. Errors of the provider or the execution environment do not count; they end the run directly.

### The context window

The context window is not a budget red line but a different matter: it concerns whether things "still fit", and when they do not, the history should be tidied up instead of ending the run.

- When the model's window is known, the run yields with `ContextLimitReached` once the estimated size of the request to be sent reaches a given share of the window (80% by default); a request whose estimate plus the reserve for the reply exceeds the window is never sent.
- When the window is not known, this is triggered only when the provider refuses with a structured error code (such as context too long). The system does not rely on guessing from error text.

How to tidy up is the host's decision. Both kinds of hosts summarize with the logical model `llm.summarize` (when connecting directly to an OpenAI-compatible interface, the current model is used):

- Agent Session: when a run stops fitting midway, the request is compressed back to about 30% of the window, and the same run resumes; after a run ends, if the history exceeds a given share of its budget, it is also compressed first. The window is the model window reported by AICC, or 128K when it is not known.
- xllm command line: each run is compressed at most 3 times; if it still does not fit, the run fails.

The LLM context itself does not prescribe a compression strategy: an Agent may want to summarize and continue, a workflow may want to fail and report directly, an evaluation may want to truncate hard. It only reports the fact that "it no longer fits".

## Recovery: run records

Each xllm run has a directory containing `run.json` (the run record: input, effective configuration, rendered prompts, status, result, usage) and `snapshots/` (the snapshots saved before each tool call and each inference). Command-line runs are kept in `~/.xllm/runs` by default; the runs of an Agent Session are kept under `runs/` in the session directory, in the same format.

A command-line run has three non-terminal states, `running`, `interrupted` and `paused` (resumable), and three terminal states, `completed`, `failed` and `limit_reached`. A run in a non-terminal state can be continued with `agent_tool xllm --resume [--run <id>] [message]`; a message, if given, is injected into the same snapshot as new input. `list` lists the recent runs of the current working directory, `status` shows a run's status, its effective configuration and whether it can be resumed, and `result` exports the saved result again; none of them calls the model. The process exit code tells these cases apart: 0 completed, 1 failed or limit reached, 2 argument or configuration error, 3 paused and resumable, 4 interrupted, 5 failed to write the output, 6 failed to extract the result or to validate the JSON.

```bash
agent_tool xllm "Summarize what caused the errors in this log" --file build.log --format json
agent_tool xllm list --limit 5
agent_tool xllm status
agent_tool xllm --resume
```

The output of `--format json` includes `run_id`, `status`, `resumable`, `answer`, `usage`, and `response_model`, the model actually used after AICC routing.

## The TypeScript runtime

`buckyos/xllm` in the websdk implements the same semantics: configuration, prompt assembly, the two loops, budgets and the six outcomes, run records and recovery. Its core uses only Web standard APIs such as `fetch` and `AbortController`, so the same code runs in browsers, Node and Deno.

In a browser, what it can do is limited to what JS embedded in the page can do: there is no new server interface and no privileged token, and model calls use the page's own session. A browser has no general-purpose execution environment. A website uses `createSiteRuntime` to wrap its own JS functions into a `site` execution environment; the scenario name is part of its identity, and configuration can only narrow its capabilities further. `siteTools` are optional basic tools that turn the page's resources and commands into `read`, `write`, `edit` and `exec`. The loop never executes code produced by the model.

The Deno host (`buckyos/xllm/deno`) implements the `native` execution environment and file-based run storage, and behaves the same as the Rust version.

## Implementation

- `src/frame/llm_context/src/`: the LLM context loop, snapshots, suspension and resumption (`context_loop.rs`, `behavior_loop.rs`, `context_derive.rs`, `request.rs`, `outcome.rs`, `json_check.rs`, `context_window.rs`)
- `src/frame/agent_tool/src/prompt_engine.rs`: the behavior template engine `PromptRenderEngine`
- `src/frame/agent_tool/src/xllm.rs`: the xllm SDK: parsing and merging `.llm_context`, section templates, prompt assembly, the AICC provider, run records and recovery
- `src/frame/agent_tool/src/run_local_llm.rs`: the `agent_tool xllm` command line
- `src/frame/agent_tool/src/xllm_vectors.rs`: test vectors shared with the TypeScript version
- `src/frame/agent_tool/src/step_record.rs`: `XmlStepRenderer`, rendering of the behavior loop's step history
- `src/frame/agent_tool/src/text_budget.rs`: the 16K-token budget for a single result
- `src/frame/agent_tool/src/llm_bash.rs`: the `shell` tool and output truncation
- `src/frame/agent_tool/src/task_model.rs`, `tasks.rs`, `task_bridge.rs`: long tasks and the wait budget within a call
- `src/frame/agent_tool/src/exec_tracking.rs`: finding calls that may be executing during crash recovery
- `src/frame/agent_tool/src/llm_compress.rs`: history compression
- `src/frame/agent_tool/src/runtime/`: execution environments and the `{{runtime.*}}` information
- `src/frame/lib_opendan/src/runner/assembler.rs`: assembly of the system and of input batches for an Agent Session
- `src/frame/lib_opendan/src/runner/input_view.rs`: input template variables and named formats
- `src/frame/lib_opendan/src/runner/history.rs`: rebuilding a session's history from the worklog
- `src/frame/lib_opendan/src/runner/mod.rs`: a session's history budget, default window and compression ratio (`RunnerOptions`)
- `src/frame/lib_opendan/src/protocol/behavior.rs`: behavior configuration (`[prompt]`, `[budget]`, `[reply]`, `[tool]`, `[entry]`)
- `src/apps/jarvis_agent/agent/agent.toml`, `behaviors/`: Jarvis's base `llm_context` and behavior examples
- `src/xllm/` in the `buckyos-websdk` repository: the TypeScript runtime (`core/`, `runtime/`, `hosts/browser/`, `hosts/deno/`, `providers/aicc.ts`)

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [LLM Context design](<../design/llm_context/LLM Context 设计.md>)
- [A quick look at the Agent Loop built on LLM Context](../design/llm_context/readme.md)
- [xllm Rust SDK reference](../design/llm_context/xllm_rust_sdk.md)
- [xllm TypeScript runtime](../design/llm_context/xllm_ts_runtime.md)
- [Prompt Render Engine](../design/llm_context/prompt_render_engine.md)
- [Render Prompt template variables](../design/llm_context/Render_Prompt_Template_Variables.md)
