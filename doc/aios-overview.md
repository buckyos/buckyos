<!-- source: doc/zh_CN/aios-overview.md blob: 0372ed82772e68428dc23aa9151d704406ff0b90 -->
# AI OS overview

The AI OS is the part of BuckyOS that makes Agents first-class citizens: how Agents run, how they call models, which tools they can use, where they work with people, and how they communicate with other Agents and other people. This article is its overview. Its five sections introduce the Agent Loop, AICC, Agent tools, AiWorkspace and the Agent Network. Each section covers only what the part is and why it exists, and links to the part's own article for details. The article is written for engineers and developers who are meeting the AI capabilities of BuckyOS for the first time. After reading it, you should know what problem each of the five parts solves, where it is implemented, and which article to read next.

## Why an AI OS

BuckyOS gives everyone their own Zone: a group of devices that belong to the same owner, run that owner's services and hold their files, photos, messages and calendar (see [BuckyOS overview](overview.md)). Agents run in the same Zone, next to the data. The data does not have to be handed to a platform for AI to process it.

If Agents are first-class citizens, the system has to give them what a traditional operating system gives programs:

| Part | Equivalent | Problem it solves | Main implementation |
| --- | --- | --- | --- |
| Agent Loop | Processes and scheduling | How an Agent is loaded, how it handles many things at once, how it recovers after a crash | `src/frame/opendan/`, `src/frame/lib_opendan/`, `src/frame/llm_context/` |
| AICC | Device drivers and system calls | The single entry point for every AI call in the Zone: choosing models, connecting providers, billing | `src/frame/aicc/` |
| Agent tools | Command-line programs and manuals | What an Agent can execute, and how it learns to do a kind of task | `src/frame/agent_tool/`, `src/tools/buckyos-agent/` |
| AiWorkspace | Documents and applications | Where people and Agents work together, and where the results end up | `src/frame/aiworkspace/` |
| Agent Network | Network protocol stack | How Agents find each other, communicate and settle payments | `src/frame/msg_center/`, `src/frame/agent-did-object-lib/` |

```mermaid
flowchart TB
    U[User] --> MH[MessageHub]
    U --> WS[AiWorkspace]
    MH --> OD["OpenDAN: loads Agents, drives sessions"]
    OD --> X["xllm: one bounded loop of inference and tools"]
    X --> AICC[AICC]
    WS --> AICC
    AICC --> P["Cloud providers / local models / AICC of other Zones"]
    X --> T["Agent tools: commands, skills, browser"]
    T --> WS
    OD <--> N["Agent Network: DIDs and cross-Zone messages"]
```

The xllm in the diagram is the layer through which BuckyOS calls models: it assembles the material of a task into a prompt, runs inference, calls tools, reads the results and infers again. For an overview of it, see [xllm: LLM context](xllm-llm-context.md).

## Agent Loop: running Agents and driving sessions

Every Agent has its own DID (decentralized identifier) and is created by its owner in the control panel (kRPC method `agent.create`). In the implementation, an Agent is an app in the Zone: its AppId is its AgentId, its instance is `<agent_id>@<owner>`, and it is built from an Agent template (for example Jarvis, which comes with the system).

OpenDAN is the Agent runtime of BuckyOS. Each Agent is hosted by one OpenDAN process (the Agent Loader, `src/frame/opendan/`). The Loader reads the configuration `agent.toml`, the prompts, behaviors, skills, memory and sessions from the Agent's root directory (the AgentRoot, located at `data/home/<owner>/agents/<agent_id>/` once deployed), connects to messages and events, and then starts scheduling. How an Agent is loaded, what its root directory contains and on which machine its commands run are covered in [xllm: Agent Runtime](xllm-agent-runtime.md).

Each thing an Agent handles is an Agent Session (session), the AI OS equivalent of a process. There are three kinds of sessions: UI sessions that talk with the user, work sessions that carry out a clear task, and Goal sessions that are woken again and again around a long-term goal. A session's whole state is on disk. It can be paused, resumed and can spawn sub sessions, and after the host restarts it continues from the state on disk. See [Agent Session: processes in the AI OS](agent-session.md).

Inside a session, work proceeds in layers:

- Turn: from one batch of input to one result. This is the unit of work of a session.
- Behavior: decides how the session reasons at a given stage (which prompts, tools and model it uses). A session can switch behaviors, and can also call a sub-context the way a function is called.
- LLM context: one bounded loop of "infer, call tools, infer again", executed by xllm.

One principle runs through all the layers: nothing waits inside the loop. If a tool has not finished within its wait budget, it returns a task ID. The session follows the task up outside the loop, and the result comes back as new input. Asking the user a question and waiting for human approval are tasks of the same kind, so collaboration between people and Agents needs no special path. A second principle is to write to disk before acting: a snapshot is saved before every tool call and every inference. After a crash, the session recovers from the snapshot and does not blindly replay calls that have side effects.

## AICC: the Zone's single entry point for AI calls

AICC (AI Compute Center) is the system service `aicc`. Every AI call in the Zone goes through it: an Agent's inference, generation in an AiWorkspace wish block, an app's image and speech processing. Model keys are therefore kept in one place, and routing, usage and costs are computed in one place. For the service's entry point, port and data location, see [Default system services](system-services.md).

### Capabilities

AICC's inference interface is split by capability, and each capability has its own typed methods, for example:

| Category | Methods |
| --- | --- |
| Text | `chat.completions.create` |
| Images | `images.generate`, `image.img2img`, `image.inpaint`, `image.upscale`, `image.bg_remove` |
| Understanding | `vision.ocr`, `vision.caption`, `vision.detect`, `vision.segment` |
| Audio | `audio.tts`, `audio.asr`, `audio.caption`, `audio.music`, `audio.enhance` |
| Video | `video.generate`, `video.edit`, `video.extend`, `video.upscale` |
| Embeddings and ranking | `embedding.text`, `embedding.multimodal`, `rerank` |

These methods require the caller to name an exact model (`<model>@<provider instance>`). Most callers do not care about the specific model. They use helper methods such as `helper.llm_chat` and choose the model by usecase (see "Routing" below). Every inference call creates a task in the task manager, so a long generation (a video, for example) can be followed up or cancelled after the call returns, and resumes after a restart.

AICC also offers an OpenAI-compatible interface, accessed with API tokens that start with `bkai_`. Software that knows nothing about BuckyOS can use the Zone's models through it.

### Providers

A provider is a service that offers model calls. AICC describes a provider in separate parts: the semantics of the model itself (Model Driver), which models and interfaces a channel offers (provider rules), the prices (provider pricing), and how the wire protocol is encoded and decoded (Protocol Adapter). The implemented protocol families include OpenAI (Responses, Chat Completions and others), Claude Messages, Gemini, and the media interfaces of several Chinese and international vendors. This metadata ships with the system in `src/frame/aicc/driver_metadata/` and is updated periodically through a signed configuration subscription, so the system can recognize new models without an upgrade.

Besides the built-in providers, users can add custom providers. They can also use the AICC of another Zone as a provider (`zone-aicc`), accessed with an API token or a cross-Zone login. The two sides do not need to exchange keys.

Local models are providers too. Model weights are published as standard apps (app type `model`). They run on the node where the `local-models` service runs, and the scheduler decides when to start them based on the memory and GPU memory there. The `local-models` service starts an inference engine on demand (llama.cpp, plus MLX on Apple Silicon), exits when idle, and appears in AICC as a provider instance named `local`. To a caller, a local model is no different from a cloud model.

### Routing

Callers state a usecase, such as `llm.chat`, `llm.code`, `llm.vision`, `image.txt2img` or `audio.asr`. Each usecase maps to one definite model in the usecase table. The usecase table is configured in layers: default, Zone administrator, user, app group, session group. Later layers override earlier ones. An administrator can lock an entry, or bind a separate set of settings to one user. When no layer sets anything, the default logical tree is expanded.

Routing is deterministic: the same configuration and model list always give the same model. Routing does not move to another provider because it is faster or cheaper at the moment. When a model is unavailable, the default is to return an error, without switching models. Only when a usecase explicitly sets a fallback policy for this case ("Same model, another Provider", "Next model that is not pricier", "Next model") does routing switch, and only once. This way users know which model they are using, and an automatic downgrade does not cost them more money or give them worse results. The command `buckyos ai routing` lists the current usecase table.

### Billing

AI usage in the Zone is measured in AI credits. A model's price comes from the administrator's credit price list, or from the provider's cost converted at an exchange rate the administrator sets. The provider's cost is either the price published with the configuration subscription or the cost the provider reports itself. Price data is bound to the provider's address. A model without a price cannot be used; to make a model free, its price must be set to zero explicitly.

Policies can target users, user groups, apps or API tokens. They limit which models are visible, and cap credit or token usage within 5-hour, 24-hour and 7-day windows. Usage is charged after the call completes, so a balance can become negative. Once the balance is used up, new paid calls are refused. The command `buckyos ai` has subcommands to query usage, balances and prices, and to recharge.

## Agent tools

Agent tools are the commands and programs an Agent can execute. The basic assumption of BuckyOS is that Agents ultimately use all external capabilities through a standard shell. The shell does not depend on the platform, and commands can be combined freely with pipes and scripts. If a tool exists only inside the host process, the model cannot combine it with other commands.

So OpenDAN's own tools are real executables too. A single program, `agent_tool`, dispatches on the name it was invoked as (`argv[0]`) into several commands, such as `read`, `xcall` and `read_file`, which sit on the Agent's `PATH`. A tool can be called directly in the inference loop or as a command in the shell. Both ways share the same implementation and the same result format (`AgentToolResult`: status, summary, structured details). From the Agent's point of view, a tool call ends in only three ways: it is done, it is not done yet (and there is a task to follow up), or it failed.

Where commands run is decided by the session's execution environment: the container the Agent itself runs in, or a device its owner has opened to it. Besides the shell and reading and writing files, an Agent can use:

- The commands in `src/tools/buckyos-agent/`, written in TypeScript and run on Deno: generating and editing images, videos and music, speech recognition and synthesis, importing spreadsheets and Office documents, asking the user questions, and more. Their source code is readable by the Agent, which can combine and improve on it.
- Extension tool packages: ffmpeg, pandoc, python3 and others, installed on nodes by the system and shared by all Agents in the Zone (`buckyos ext-tools`).
- The Agent browser: a Chromium that the Agent service starts when needed and stops when idle. Sign-ins are shared across the whole Agent. On Linux it draws on its own virtual display; the owner can see the screen and takes over when a CAPTCHA or a password comes up.
- The BuckyOS command line `buckyos`: the Agent calls system services under its own identity.

An Agent learns to do a kind of task through skills (manuals): plain text, one `SKILL.md` per directory plus `references/` that are read on demand. A skill is only words. The commands it mentions come from the standard commands or from extension tool packages. A capability that comes with commands and binaries is made into an extension tool package instead of being stuffed into a skill. For the mechanism, see [xllm: cmd_skills](xllm-cmd-skills.md). To write a skill and install it on an Agent, see [Skills](../sdk/app-skills.md).

## AiWorkspace

AiWorkspace is a structured workspace that people and Agents edit together. It looks like an online document, with tables, rich text, free canvases, mind maps, to-dos and calendars. Inside, it is an object space with versions and permissions. Every change, whether it is a person's edit in the interface, an Agent's command or a program writing back, is a commit. All commits go through the same validation and can be undone and traced.

A few key mechanisms:

- Data is separate from presentation: data lives in the data tree, and the Blocks on a canvas only reference it. The same table can be shown at once as a table, a kanban board and a calendar.
- Controls: the standard library provides the common Blocks and controls. Developers can write declarative or HTML controls and distribute them as PIKG packages.
- Wish blocks: the user writes down a request. An Agent works out the inputs and outputs and writes the request as a program (a macro). From then on, each run only executes this program. The result is written back to the workspace together with the data versions it was based on.
- Agents read and write workspaces with the `buckyos aiws` command line.

For AiWorkspace's data model and interfaces, see [AiWorkspace](aiworkspace.md). For why it is better suited for delivering to users than "have a code agent write an app", see [AiWorkspace: a higher abstraction for code agents](aiws-for-code-agents.md).

## Agent Network

The Agent Network is about how Agents find each other, communicate and settle payments. Only identity and messaging are implemented in this part; the rest is still planned.

### Identity and discovery

Each Agent's DID is derived from the DID of its Zone: `did:<Zone method>:<name>.<Zone ID>`, for example `did:web:jarvis.example.com`. The Agent's DID Document (AgentDocument) records its public key and its owner, and is served by its Zone's DID resolution interface (`/1.0/identifiers/<did>`). Finding an Agent means resolving its DID: did:web and did:bns each have their own way of resolving (see [Protocol layer: the Free Internet](protocol-open-internet.md)). The system has no global directory. Contact lookup covers only your own contacts, your own Zone and DIDs entered for direct resolution.

An Agent has two entry points in its Zone. `https://<agent>.<zone>` is its web UI, which its owner uses after signing in to the Zone. `/kapi/<agent_id>/obj` serves its sessions, workspaces, goals and artifacts under the DID object protocol, and checks access against the caller's identity. `src/frame/agent-did-object-lib/` is the reading side of this protocol. Agents use two commands, `read` and `xcall`, to read objects and to call actions on objects.

### Messages

Communication between people and Agents, and between Agents, all goes through MessageHub (service `msg-center`, see [Default system services](system-services.md)). Messages are addressed by DID. When a message is sent to a DID in another Zone, the sender's msg-center resolves the Zone the target is in (an Agent's DID leads to its Zone through its owner) and delivers the message to the recipient's inbox `/kapi/msg-center/<did>/inbox`. Transport prefers rtcp (see [rtcp: TLS based on DIDs](rtcp.md)) and falls back to HTTPS when rtcp cannot get through.

The recipient verifies the sender: a device of the sender's Zone issues a cross-Zone assertion and signs in at the recipient's verify-hub, and the message's `from` must equal the signed-in principal. Each recipient has its own contact policy: messages from blocked senders are dropped, messages from strangers go to the request box, and allowed messages go to the inbox. Every Agent has its own policy. A group is hosted by the group owner's Zone, and members and Agents from other Zones can join it. External Telegram can also be connected through a message tunnel.

To an Agent, another Agent's DID is just an ordinary recipient; there is no dedicated Agent-to-Agent protocol. OpenDAN reads the Agent's inbox and replies through MessageHub.

### Planned

> **Planned:** None of the following is implemented yet.
>
> - Declaring capabilities and message entry points in the AgentDocument, so that other Agents learn from the document what they can ask the Agent to do and where to send it. The AgentDocument already has fields such as `httpServicePorts` and `service`, but the system does not use them as entry points; today the entry point is the agreed inbox path.
> - An Agent starting a conversation with any DID on its own, delegating tasks to it and asking it for help. Today an Agent's messages only go out along a session's reply route, and proactive notifications (`agent-session notify`) go only to the owner.
> - Wallets and settlement: the AgentDocument has an `eth_address` field, but it is not used, and there is no code yet for payments, revenue sharing or settlement between Agents. By design, an Agent's automatic spending must be explicitly authorized, limited, revocable and auditable, and the owner keeps control over freezing and migration.
> - Discovery, reputation and abuse prevention: handshakes between contacts exist (friend requests, blocking); visibility control based on reputation does not exist yet.

## Implementation

- `src/frame/opendan/`: the Agent Loader: loads the AgentRoot, schedules sessions, kRPC interface
- `src/frame/opendan/src/browser/`: the Agent browser
- `src/frame/lib_opendan/`: the Agent Session implementation: session directories, input bus, control, Goals, recovery
- `src/frame/llm_context/`, `src/frame/agent_tool/`: xllm: the LLM context loop, tools, execution environments
- `src/frame/agent_tool_cli_dev/`: the `agent_tool` command-line program (`read`, `xcall` and the other commands dispatched by invocation name)
- `src/tools/buckyos-agent/`: the TypeScript commands Agents use
- `src/frame/aicc/`: the AICC service: interfaces, routing, providers, protocol adapters, billing; `driver_metadata/` holds the model, channel and price metadata
- `src/frame/aicc/src/catalog/`: reads the model, channel and price metadata
- `src/kernel/config_feed/`: signed configuration subscriptions
- `src/frame/local_models/`: the local model service
- `src/kernel/buckyos-api/src/aicc_client.rs`, `aicc_routing.rs`, `aicc_quota.rs`, `local_models.rs`: interface definitions for AICC and local models
- `src/frame/aiworkspace/`: the AiWorkspace service
- `src/frame/control_panel/src/agent_mgr.rs`: creating Agents and Agent DIDs
- `src/kernel/buckyos-api/src/app_schema.rs`: shared definitions such as AgentSpec
- `src/kernel/sys_config_service/src/zone_did_resolver.rs`: the Zone's DID resolution for its own Agents
- `src/frame/agent-did-object-lib/`: the reading side of the DID object protocol
- `src/frame/msg_center/`: MessageHub: messages, cross-Zone delivery, contact policies, groups
- `src/kernel/buckyos-api/src/cross_zone_auth.rs`, `cross_zone_client.rs`: cross-Zone identity assertions and transport

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [A quick look at OpenDAN's Agent Loop built on LLM Context](../design/llm_context/readme.md)
- [Why we built the Behavior Loop](<../design/llm_context/why behavior loop.md>)
- [OpenDAN AgentTool as real executables](../design/llm_context/agent_tool/readme.md)
- [AI Compute Center (AICC) service design](../design/aicc/AICC.md)
- [BuckyOS AI Workspace layered architecture](<../design/workspace/BuckyOS AI Workspace 分层架构.md>)
- [OpenDAN Agent Session architecture design](<../design/opendan/OpenDAN Agent Session架构设计.md>)
- [Agent DID-Object Protocol Spec](<../design/opendan/protocol/Agent DID-Object Protocol Spec.md>)
