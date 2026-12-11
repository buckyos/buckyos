<!-- source: doc/zh_CN/xllm-agent-runtime.md blob: 0e9f3716f87b0968b51600004a681115a15740b1 -->
# xllm: Agent Runtime

This article covers how BuckyOS gets an Agent running: where the Agent's process comes from, where its data is kept, how its sessions are driven, how behaviors switch, on which machine commands run, and how the Agent calls the system services of the Zone. It is written for contributors who want to understand or change how Agents run, and for developers who write templates and tools for Agents. The state, turns, input, control and recovery of sessions (Agent Sessions) are covered in [Agent Session: processes in the AI OS](agent-session.md); what happens inside one model call is covered in [xllm: LLM context](xllm-llm-context.md).

## Layers

The Agent runtime has four layers, from bottom to top. Each layer does only its own job:

| Layer | Location | What it does |
| --- | --- | --- |
| LLM context | `src/frame/llm_context/` | One bounded inference loop: inference, dispatching tools, suspension and resumption |
| Runtime layer | `src/frame/agent_tool/` | Tools and execution environments: on which machine `shell` and the file tools execute, long tasks, xllm run records |
| Session layer | `src/frame/lib_opendan/` (package `libopendan`) | Session input, turns, state commits, behavior switching, sub sessions, Agent State (the Agent's state files and services) |
| Loader | `src/frame/opendan/` | The resident process: hosts all sessions of one Agent and offers services to the outside |

```mermaid
flowchart TD
    MC["msg-center / kevent / TaskMgr"] --> L["opendan: Agent Loader"]
    L --> S["libopendan: Supervisor and session driving"]
    S --> X["xllm: host-assembled run"]
    X --> C["llm_context: inference loop"]
    C --> T["agent_tool: tool dispatch"]
    T --> R["Execution environment: private / node"]
    X --> A["AICC"]
```

One principle runs through all of this: the Loader contains no prompts and no special cases for particular behavior names, does not parse model output, and does not rewrite session state directly. Everything about "how the Agent thinks" is in the Agent's template (prompts, behaviors, manuals); the session layer only drives sessions forward according to the configuration. Changing the template therefore changes the Agent, with no code changes.

## The OpenDAN Loader: one process hosts one Agent

OpenDAN is the Agent runtime infrastructure of BuckyOS, and `opendan` is its Loader program. One `opendan` process hosts only one Agent.

### An Agent is an app

The system does not create any Agent in advance. Users create Agents for themselves with the Create Agent wizard (opened from the My Agent entry in Desktop, or the Add Agent button on the Users & Agents page). control-panel uses an Agent template to build an independent app for the new Agent:

- The AppId equals the AgentId (such as `jarvis.test.buckyos.io`), and the app instance ID is `<agent_id>@<owner>`;
- The Agent has its own DID and is bound to this app instance through `AgentSpec`; the Agent's identity is not the app's identity;
- The template is a PIKG package (PIKG is the package format of BuckyOS) in the `agent` category, with an `agent` subpackage (the Agent's configuration, prompts, behaviors and manuals), and optionally an `agent_skills` subpackage (skills distributed with the template). The template that comes with the system is Jarvis (`src/apps/jarvis_agent/`).

The Agent's records in system-config are under `users/<owner>/agents/<agent_id>/`: `spec` (the binding and the Agent document), `settings` (the owner's settings: role additions, execution environments, the group chat switch and so on), `profile` (the profile card), `info` (written by the Loader after a successful load; control-panel uses it to tell that the Agent is ready), and `key` (the Agent's private key, read only by control-panel to sign on the Agent's behalf; the Agent's own process cannot read it).

### Where it runs

The scheduler assigns a node to the Agent as it does for other apps, and node-daemon starts it. There are two ways of running:

- Container (the default): `opendan` runs in a container of the aios image. The container mounts the AgentRoot (read-write), the owner's home directory (read-write or read-only, according to the permission chosen when the Agent was created), the extension tools volume and the BuckyOS command-line tools.
- Host process: when the product does not enable containers (for example BuckyOS Desktop on Mac and Windows), an Agent of the Zone owner that has set a node's local execution environment as its default runs directly as the `bin/opendan/opendan` process on that node, without an image.

During development, you can also use `src/debug_jarvis.sh` to run an existing Agent in the foreground on the host machine, with real messaging, AICC and kmsg services; or use `opendan --dev` to run without a Zone, taking input from a local file queue.

### What happens at startup

The startup order in `loader.rs` is:

1. Confirm that the AgentRoot belongs to this Agent (see the next section);
2. Sync the AgentRoot with the deployed template package;
3. Write the instance role (the Agent's name and the owner's role additions), and follow changes to the settings while running;
4. Read and validate `agent.toml`; on a configuration error, report it and exit;
5. Open Agent State (the file implementation);
6. Build the Supervisor and attach the Goals, start the browser module and the sync tasks for workspace data sources;
7. Start the HTTP service: the kRPC interface and the Agent's web UI;
8. Start hosting sessions, and notify the owner which sessions were interrupted by the last stop;
9. Start the message bridge of UI sessions, the settings watcher, the cancel bridge of Task Center, and so on;
10. Write `info`.

The service port is assigned by the scheduler; the default is 4060. The kRPC interface of Agent State is mounted at `/kapi/opendan`, and also at `/kapi/<agent_id>` for Desktop to reach through the ZoneGateway; the web UI reaches it through `/api/opendan` on the same origin. Callers must carry a session token issued by verify-hub, and the principal must be this Agent's owner or the Zone's root. Calls made under an app or Agent identity (for example another Agent of the owner) are further authorized method by method. The only exception is the AiWorkspace service: it can call `sync.run` and `sync.get` to run the sync programs behind workspace data sources.

### What it hosts

- UI sessions: the Loader receives messages from msg-center and, following the `[[loader.ui]]` rules in `agent.toml`, sets up sessions with users (`msg.chat`, one session per conversation partner) or groups (`msg.group`, one session per group). Only the owner's messages enter a session; other people's messages are only marked as read, with no model call and no reply. In a group chat, a turn starts only when the trigger condition set by the owner is met (by default, an @ from the owner).
- Work sessions and plan sessions: created by other sessions; the Loader hosts and drives them.
- Goals: the Agent's long-term goals. The Loader sets up a Goal session for each Goal in the Goal list and delivers chances to run on schedule.
- Each turn corresponds to a task in TaskMgr (`opendan.agent_turn/v1`), so the owner can see in Task Center what the Agent is doing, and can cancel it from there.
- Files produced by sessions are stored as named objects in the NamedStore and bound to this Agent's `artifacts` app object bucket.

## AgentRoot and templates

Each Agent has a root directory (the AgentRoot, also called the AgentRootFS) that holds all its persistent state. It is located at:

```text
$BUCKYOS_ROOT/data/home/<owner>/agents/<agent_id>/
```

In the container it is mounted at the same path. Its main contents:

| Path | Content |
| --- | --- |
| `agent.toml` | The Agent's configuration: model, Loader, templates for each kind of session |
| `role.md`, `self.md` | Identity text, placed at the start of every session's system |
| `behaviors/` | Behavior configurations (`<name>.toml`) and shared fragments (`.inc`) |
| `cmd_skills/`, `plan_skills/`, `goal_skills/` | The three kinds of skill manuals; see [xllm: cmd_skills](xllm-cmd-skills.md) |
| `skills_drafts/` | Skill drafts written by the Agent, waiting for the owner to install them |
| `goal_checks/`, `goal_jobs/` | Check scripts and jobs of Goals |
| `tools/` | Tools written by the Agent itself |
| `memory/` | Memory |
| `sessions/` | One directory per session: configuration, state, worklog, xllm runs |
| `state/` | Agent State: the session registry, the execution environment registry, the workspace registry, Goals and so on |
| `.meta/` | Metadata such as the identity file, the template sync list and role additions |

### Identity

`.meta/identity.json` records which Agent this directory belongs to (the DID and the object ID of the Agent document). If it records another Agent, or an Agent of the same name that was deleted and created again, the old directory is moved as a whole to `agents/.archived/<agent_id>-<timestamp>` and a new, empty directory is started. The new Agent inherits no data.

### Template sync

The `agent` subpackage of a template (such as Jarvis) is an initial AgentRoot: `agent.toml`, `role.md`, `self.md`, `behaviors/`, the various skills, Goal check scripts, texts in several languages and so on. Each time the Loader starts, it syncs the root directory with the deployed template package. The rule is "keep local changes":

- New files are copied over;
- Files that neither the Agent nor the owner has changed follow the template's updates; files removed from the template are deleted if they have not been changed;
- Changed files are kept and are not overwritten by the template;
- `agent.toml` is merged three ways, key by key: keys changed locally are kept, the rest follow the template.

What was installed and from which package is recorded in `.meta/rootfs_sync.json`. `opendan rootfs-plan --agent-root <dir> --package <dir>` lists, as JSON, which files a sync would add, update, keep and delete, without changing any file. `opendan check-package <package dir>` checks a template package's `agent.toml` and behaviors by the rules the Loader applies at startup, and outputs `{"ok":true,"problems":[]}` when it passes.

This way, when a template is upgraded, neither the manuals the Agent has accumulated nor the prompts the owner has changed are lost. Note that a session freezes the identity text, behaviors and manuals it uses when it is created. A template update only affects sessions created afterwards, and UI sessions that get frozen again (see [Agent Session](agent-session.md)).

### `agent.toml`

`agent.toml` has several parts:

- `[llm_context]`: the base model configuration of all sessions, in the same form as `.llm_context`. Jarvis uses `provider.type = "buckyos"` and `model = "llm.chat"`, that is, a logical model through AICC.
- `[loader]`, `[[loader.ui]]`, `[loader.goals]`, `[loader.browser]`: how the Loader works, for example how long a session stays idle before it is unloaded, which kind of message creates which kind of session, and whether Goals and the browser are enabled.
- `[session.<class>]`: the templates of each kind of session. Jarvis defines the classes `ui`, `group`, `work`, `plan_simple` and `goal`; each sets the default behavior, the default manuals, the end policy, the nesting depth and so on.

## Driving sessions

A session (Agent Session) is the execution unit in which an Agent handles one thing. UI sessions that talk with the user, work sessions that complete a piece of work, and Goal sessions that advance a long-term goal are all sessions; only their templates differ. The rules for turns, input, control and recovery are in [Agent Session: processes in the AI OS](agent-session.md); this section covers only the runtime side.

The Supervisor in the Loader (`libopendan::host`) runs a drive loop for each unfinished session driven by this process. It takes a batch of input, renders it into one user message and injects it into the current LLM context run (if there is none, it creates one according to the behavior configuration), runs it, and then, according to the run's outcome (see the six outcomes in [xllm: LLM context](xllm-llm-context.md)), decides whether to close the turn, switch behaviors, or keep the turn open and wait for the outcomes of long tasks and sub sessions to come back as new input. A session that has been idle for longer than `idle_unload_secs` and has no pending work is unloaded, and loaded again when new input arrives.

After the process restarts, the Supervisor's first scan takes over all unfinished sessions. Sessions that were working at the time of the restart do not continue automatically: they are marked as interrupted, the Loader notifies the owner, and the owner decides whether to `resume`. The others continue from their state on disk.

When a run stops because the model service is temporarily unavailable (a retryable error), the session layer keeps the run and infers again after a back-off. The interval starts at 30 seconds and doubles, up to 10 minutes; after at most 6 consecutive attempts, or 30 minutes in total, the session fails with `provider_unavailable` (`runner/retry.rs`).

### Behaviors

A behavior is the configuration that decides how a session reasons at a given stage, written in `behaviors/<name>.toml`: which loop to use, the system and input templates, the available tools, the budget, the model and the reply format. In Jarvis, UI sessions use `chat_route` by default, work sessions use `plan_simple` by default (it splits the work into a TodoList, and each Todo runs in its own work session), simple one-off work uses `work_simple`, and Goal sessions use `goal`.

A behavior can hand the session over to another behavior. How is decided by the `[entry] mode` of the target behavior:

| Mode | What the target has | After it ends |
| --- | --- | --- |
| `switch_context` | Its own context: its own system, tools, model and history | Does not return automatically; going back needs another handover |
| `create_sub_context` | A new sub-context that carries only the history the caller chooses to pass on | The result is handed back to the caller |
| `fork` | A branch of the caller's context: the same system and tools, and the full history up to the fork point | The result is handed back to the caller |

The advantage of `fork` is that the prefix is exactly the same as the caller's, so the provider's prefix cache keeps working. Jarvis's `analyze_intent` is a `fork` target: with `[tool]` it declares itself as a function `try_analyze_user_intent` that the caller's model can see. When a UI session calls it, it analyzes the user's intent in a branch, creates a work session or a Goal, and then hands the result back to the conversation. A sub-context can call further sub-contexts; the maximum depth is limited by `max_process_depth`.

All these switches happen within the same session and the same turn, and do not isolate the file system or the session state. Work that needs parallelism or an independent lifecycle uses sub sessions: the parent session creates a sub session, and the sub session's outcome comes back to the parent session as an event.

When a session is created, it freezes all the behaviors it may use (the entry behavior and the closure of those listed in its `next`). Later changes in the AgentRoot do not affect this session; a UI session is frozen once more after a history compression or a long idle period.

### Tool execution

The tools the model requests are dispatched by the tool manager of the session layer. There are two kinds of tools:

- Host tools: executed inside the Loader process, for example `report`, which submits a stage or the final report, functions declared by behaviors, and `call_behavior`.
- Tools in the execution environment: `shell` and the file read and write tools, executed in the session's execution environment (next section). An Agent gets things done mainly by running commands with `shell`.

## Execution environments

"Where the Agent runs" and "where commands run" are two different things. The former is the location of the Agent Service (the Loader process). The latter is the session's execution environment (runtime): the machine on which `shell` runs, and where the default working directory is.

### The private execution environment and nodes

Every Agent has a private execution environment, with the ID `private`. It is the environment the Agent Service itself runs in: in a container, it is that aios container; when running as a host process, it is the host. It always exists and is always available.

In addition, the owner can open their own devices to the Agent in the execution environment catalog: a node connects through the Node Executor (the command execution service on the node), and `host` refers to the owner's desktop node. With `agent-session runtime list`, an Agent can see the execution environments it can use.

A session's execution environment is chosen and frozen when the session is created, and never changes afterwards:

1. If `--runtime` was given explicitly at creation, it is used;
2. Otherwise, a sub session inherits the parent session's execution environment (UI sessions do not inherit);
3. Otherwise, the private execution environment is used.

A UI session, which talks with the user, is therefore always in the private execution environment: all `agent-session` commands and skill commands run there. To do something on the owner's computer, the Agent can create a work session whose `--runtime` points to it, or, from the private execution environment, use `agent-session run --runtime <id> --cwd <directory> -- <command>` to run a single command and `agent-session copy` to copy files between the two sides.

A workspace is where the project files are. It has its own execution environment and directory, chosen separately from the session's execution environment. Binding a workspace does not change the session's default working directory: the default working directory is always the session's own working directory.

### Commands are judged when they are used

The system does not check in advance which commands an execution environment has, and does not choose manuals by it. Commands come from the BuckyOS standard commands (next section, present in every execution environment), from extension tool packages, or from software the owner installed on the node themselves. When a command is used:

- The command is there: it runs as usual.
- The extension tool package is installed, but an online item the command needs has not been downloaded to this node yet: the command asks the node to download it and waits, printing progress meanwhile, and continues once it is downloaded. For the Agent, this call simply takes longer.
- The download fails: the command reports plainly which item failed and why.
- The extension tool package is not installed: the `command not found` the shell returns is the honest result.

An online item is a large file that an extension tool package declares but does not ship, such as the browser of `ext-core` (about 200 MB). Only the node's node_daemon downloads it, and there is only one download of the same item on the same node at a time, which several sessions wait for together. Whoever uses it first asks for it: any signed-in identity in the Zone (a user, an Agent, a service) may ask through control-panel's `ext_tools.download`, with no owner password; only online items declared by packages installed on the node can be asked for, and no new package can be installed this way. The `agent-browser` of `ext-core` prints a line of progress every 10 seconds while it waits, and on failure ends with exit code 3 and the reason; the `chromium` launcher and `page-render` wait for the browser the same way. To do the same in a script, use `buckyos ext-tools ensure <package> <online item>`.

After a failure, the next use downloads again. After the same item has failed n times in a row (n ≥ 2), a use less than min(2^(n−2) minutes, 30 minutes) after the last failure does not download: it immediately gets the last failure and the time of the next try. The count starts over after a successful download or a restart of node_daemon. Downloads the owner starts ahead of time in Desktop under Settings › Extension Tools or with `buckyos ext-tools download` follow the same rule.

For diagnosis, an execution environment can be checked:

```bash
agent-session runtime check <runtime_id>                    # check from within a session: reachability, platform, desktop
xagent runtime check <runtime_id> --commands ffmpeg,pandoc  # whether these commands are there right now; add --full for their versions
```

The result of `--commands` is only printed: it is not kept, and it does not go into prompts.

The only environment condition a skill manual can declare is its platforms (`platforms`): when the system of the session's execution environment is not among them, the session does not get that manual; see [xllm: cmd_skills](xllm-cmd-skills.md).

### How the two ways of running differ

| | Container | Host process |
| --- | --- | --- |
| When used | By default | The product does not enable containers, and the owner's Agent uses a node's local environment as its default |
| Private execution environment | The aios container | The host itself |
| File access | Only the mounted directories are visible: the AgentRoot and the owner's home (read-write or read-only according to permissions) | Follows the host's file permissions; no isolation by read-only mounts |
| Programs | The only Rust program in the image is `opendan`; `xagent`, `agent_tool` and `xcall` are links to it. Commands written in TypeScript are run by the Deno in the image | `opendan` and the other programs under `bin/opendan/` on the node |

The container is not the whole of the security boundary: what an Agent can do is ultimately decided by its identity and the Zone's permission system (next section); see [Permissions and privacy](permission-and-privacy.md).

## How an Agent calls system capabilities

An Agent uses system capabilities mainly through the command line: the model calls `shell` to run commands on the PATH, and the commands call the Zone's services under the Agent's identity. There are several reasons to use the command line instead of building a dedicated tool for each capability: commands can be taught to the model in manuals, can be combined, and can be used and debugged by people in a terminal in the same way; and the source code of commands written in TypeScript is readable alongside the runtime, so the Agent can derive its own tools from it.

### Standard commands

There is only one list of the standard environment's commands, `libopendan::baseline::STANDARD_TOOLS`: host entry installation uses it, and no extension tool package may provide a command in it. By purpose:

- Agent and sessions: `agent-session` (the entry point for operating on the current session: sessions, Goals, Todos, execution environments, workspaces, skills, tasks, file copying, asking the user questions), `xagent`, `agent_tool` (including `agent_tool xllm`), `xcall`;
- BuckyOS and AICC: `buckyos` (the unified command line for the system, apps, files, AiWorkspace, skills and more), `aicc-tool`, `ai_provider`, `ai_quota`, `ask_user`, `materialize_resource`, `resume_aicc_task` and others;
- Media: `llm_understand_media`, and the commands that generate and edit images, audio and video (`gen_image`, `text_to_speech`, `edit_video` and others).

Commands outside the standard list that a kind of skill needs are installed on nodes as extension tool packages (PIKG packages with `app_type = ext_tools`).

### Identity

Commands call services under the Agent's identity, not the owner's, and do not need the owner's private key:

- In each session's environment, and before each local command is executed, the session layer renews and injects a session token issued by verify-hub (the environment variable `BUCKYOS_APPCLIENT_SESSION_TOKEN`). If renewal fails, execution is blocked, instead of calling with an expired token.
- `buckyos`, the AICC commands and `agent_tool xllm` sign in with this token, so the usage of the Agent's model calls is recorded under the Agent.
- The session's environment also has variables such as `OPENDAN_AGENT_DID`, `OPENDAN_SESSION_ID`, `OPENDAN_AGENT_ROOT` and `OPENDAN_RUNTIME_ID`, from which `agent-session` knows which Agent and which session it belongs to, and accesses Agent State.
- Node execution environments do not have these environment variables. On each drive, the session layer writes the session information to `.opendan/session.json` in the session's working directory on the node. Next to it, `.opendan/session.token` is a token issued with the Agent's key and valid only for this session; commands on the node use it to find the Agent's services.

The server side decides what is allowed based on this identity and the Zone's permission rules. When an Agent is created, it can be given read-write or read-only access to the owner's files. A read-only Agent sees the owner's home in the container as a read-only mount, and through kRPC it can only modify its own things.

### Manuals teach the commands to the model

The model does not know by nature how to use these commands. Each session freezes a few skill manuals (the `## Commands` section) that tell the model which commands to use for a kind of task and how to check the result. Manuals are only text; the commands are provided by the standard environment or by extension tool packages. For how the two divide the work, see [xllm: cmd_skills](xllm-cmd-skills.md).

## Implementation

- `src/frame/opendan/src/main.rs`: the Loader's arguments, the Zone and `--dev` forms, dispatching between multiple entry points
- `src/frame/opendan/src/loader.rs`: startup order and exit
- `src/frame/opendan/src/rootfs.rs`: AgentRoot layout, identity, template sync
- `src/frame/opendan/src/config.rs`: the Loader part of `agent.toml`
- `src/frame/opendan/src/records.rs`: the Agent's records in system-config
- `src/frame/opendan/src/ui.rs`: UI sessions and the message bridge (only the owner gets through, group chat triggers)
- `src/frame/opendan/src/tasks.rs`: turns and TaskMgr tasks
- `src/frame/opendan/src/service.rs`: the kRPC service of Agent State and caller authorization
- `src/frame/opendan/src/objects.rs`: storing artifacts in the NamedStore and the `artifacts` bucket
- `src/frame/lib_opendan/src/host/`: the Supervisor and the Goal host
- `src/frame/lib_opendan/src/runner/`: the session drive loop (`drive.rs`, `outcome.rs`, `assembler.rs`, `history.rs`, `tools.rs`, `children.rs`), back-off for retryable errors (`retry.rs`)
- `src/frame/lib_opendan/src/template.rs`: session templates (`[session.<class>]`)
- `src/frame/lib_opendan/src/protocol/behavior.rs`, `protocol/config.rs`: behavior configuration, entry modes and inheritance
- `src/frame/lib_opendan/src/state/`: Agent State, loading and freezing of behaviors
- `src/frame/lib_opendan/src/api.rs`: session creation and execution environment freezing (`freeze_runtime`)
- `src/frame/lib_opendan/src/protocol/runtime.rs`: the execution environment registry (`private`, `host`, connection methods)
- `src/frame/lib_opendan/src/runtime/`: building a session's execution environment, binding, environment variables and verification
- `src/frame/lib_opendan/src/baseline.rs`: the standard command list, and the command probes used for diagnosis (`runtime check --commands`)
- `src/frame/lib_opendan/src/session_context.rs`: the context of session processes and the session token
- `src/frame/lib_opendan/src/transfer.rs`: copying files between execution environments
- `src/frame/lib_opendan/src/bin/`, `xagent_cli.rs`: the `xagent` and `agent-session` commands
- `src/frame/agent_tool/src/runtime/`: execution environments (native, remote_node, remote_ssh)
- `src/frame/agent_tool/src/runtime_context.rs`: injection of the session token
- `src/kernel/node_daemon/src/app_loader.rs`: starting Agent containers and host processes, mounts
- `src/kernel/node_daemon/src/ext_tools.rs`: installing extension tool packages, downloading online items, and the interval after failures in a row
- `src/kernel/buckyos-api/src/ext_tools_install/ensure.rs`: asking for an online item when it is used, and waiting for it
- `src/frame/control_panel/src/ext_tools_mgr.rs`: `ext_tools.download` (asking for an online item to be downloaded)
- `src/frame/opendan/src/browser/download.rs`: downloading the browser on its first use
- `publish/exttool/ext-core/`: `agent-browser`, the `chromium` launcher and `page-render` waiting for the browser download
- `cli/modules/ext_tools.ts` in the `buckyos-websdk` repository: `buckyos ext-tools ensure`, `download`
- `src/frame/control_panel/src/agent_mgr.rs`, `agent_signing.rs`: creating Agents, Agent records and signing on behalf of Agents
- `build_aios`: building the aios image, `opendan` and the command links
- `src/kernel/scheduler/src/app.rs`, `src/kernel/buckyos-api/src/app_schema.rs`: how an Agent runs (`agent_run_mode`, `native_agent_node`)
- `src/apps/jarvis_agent/`: the built-in Agent template Jarvis
- `src/debug_jarvis.sh`: debugging an Agent in the foreground on the host machine

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [AgentRuntime design](<../design/llm_context/AgentRuntime 设计.md>)
- [OpenDAN Agent Session Runtime](<../design/opendan/OpenDAN Agent-Session-Runtime.md>)
- [new opendan agent runtime](../design/opendan/NewOpenDANRuntime.md)
- [Agent RootFS](<../design/opendan/Agent RootFS.md>)
- [A quick look at the Agent Loop built on LLM Context](../design/llm_context/readme.md)
