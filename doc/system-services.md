<!-- source: doc/zh_CN/system-services.md blob: 27de8766cf9ce351b3a6872da5b30a4430a22750 -->
# Default system services

Besides the kernel, a newly activated Zone runs more than a dozen system services by default: control-panel, which manages users and apps; the file service nfs-server; the message center msg-center; the AI entry point AICC; and others. The BuckyOS desktop opened in a browser, and the "Files", "MessageHub" and "AI Center" interfaces on it, are all backed by these services.

This article introduces these services one by one: what each does, where to reach it (service name, gateway path, port, desktop interface), where its data lives, and which commands view or operate it. It is written for engineers, developers and operators who are new to BuckyOS. After reading it, you can map an interface on the desktop, a service name in a log, or a directory on disk to a specific service.

Kernel services (system-config, the scheduler, node-daemon, verify-hub and others) are only listed in a short table; see the kernel article for each one for details. The boundaries and shared conventions of the frame service layer (how services log in, how they declare data, what they can access) are covered in [Frame services](frame-services.md) and not repeated here.

## Overview

### What counts as a "default service"

When a Zone (a logical cloud made of a group of devices the user owns) starts for the first time, the scheduler generates the initial content of system-config (the Zone's KV source of truth) from the boot parameters. It includes the specs of 13 services, each written at `services/<service name>/spec`:

`verify-hub`, `scheduler`, `task-manager`, `kmsg`, `repo-service`, `aicc`, `msg-center`, `nfs-server`, `aiworkspace`, `homestation`, `local-models`, `workflow`, `control-panel`.

In this article, "default services" means these 13, plus a few kernel processes that need no spec and always run (system-config, node-daemon, cyfs-gateway). Two other kinds of things also come with the system, but in a different form:

- The Agent runtime OpenDAN is not a global service: each Agent is an app built from a template, and each runs its own OpenDAN process.
- Preinstalled apps (the text editor and Systest) and the Agent template Jarvis are registered in `system/install_settings`, and control-panel installs them through the normal app flow.

### How services get running

These 13 services follow the same deployment path:

1. The spec is written at `services/<service name>/spec`. All are of type `KernelServiceSpec`, and each service expects 1 instance. The spec declares the port, the external path (by default `/kapi/<service name>`), and the RDB instances and buckets the service uses.
2. The scheduler picks a node for the service (it only considers OODs and server-type nodes in the ready state; the OOD is the node that hosts the core services) and writes it into the `kernel` table of that node's node config `nodes/<node>/config`.
3. node-daemon on the node reads the node config and starts the program from `$BUCKYOS_ROOT/bin/<service name>/` as a host process. Once running, the service periodically writes its instance state (node, port) to `services/<service name>/instances/<node>`.
4. The scheduler collects the instances from all nodes, writes the service discovery result `services/<service name>/info`, and updates the route tables of the gateways on each node.

So the frame services under `src/frame/` are currently registered in the `kernel` table of the node config just like kernel services, and run as host processes. In the permission policy `system/rbac/policy` that the scheduler generates, all 13 services belong to the `kernel` group. For how the scheduler derives these configurations, see [Kernel: scheduler](kernel-scheduler.md); for the startup order, see [Kernel flow: boot](flow-boot.md); for permission groups, see [Permissions and privacy](permission-and-privacy.md).

### How to reach a service

Browsers and apps do not connect to a service's port directly; they go through a gateway. Browsers reach ZoneGateway (the Zone's external entry point, `80` / `443`); processes on a node and apps in containers reach the local NodeGateway (`127.0.0.1:3180`). Between system services, a target on the same node is reached directly on its port; otherwise the call also goes through NodeGateway. The gateway finds the target service in two ways:

- The path `/kapi/<service name>`: all kRPC (the RPC protocol between system services) traffic uses this path, which works under any subdomain of the Zone. The gateway looks up the service name in the service discovery table and forwards to a local port, or through an rtcp tunnel to another node.
- A few services also take Zone-level paths or subdomains, for example the file protocol `/nfs/v1/*`, the publishing protocol `/home/*`, and the share domain `share.<zone>`. The sections below list them one by one.

Service ports are internal to the node and do not need to be opened to the outside. `nfs-server`, `aiworkspace` and `local-models` listen only on `127.0.0.1`; the other services currently listen on all addresses. For the full list of ports and firewall recommendations, see [Paths and ports](../sdk/enterprise/paths-and-ports.md); for the details of gateway routing, see [Kernel: cyfs-gateway](kernel-gateway.md).

Most services first check the session token issued by verify-hub on each request, then authorize it against the permission policy. There are two exceptions: kevent's HTTP entry `/kapi/kevent/*` does not require a token, and kmsg does not check the caller's token or permissions. See [kevent and kmsg](flow-kevent-kmsg.md).

### Summary table

| Service name | Source | Port | Gateway entry | Desktop interface | Log directory |
| --- | --- | --- | --- | --- | --- |
| `control-panel` | `src/frame/control_panel/` | 4020 | `/kapi/control-panel`, SSO paths, the `<zone>` root, the `www.` `sys.` `homestation.` `messagehub.` subdomains | The desktop itself; Settings, Users & Agents, App Service, Diagnostics | `control-panel` |
| `repo-service` | `src/frame/repo_service/` | 4000 | `/kapi/repo-service` | Publishing in App Service | `repo_service` |
| `task-manager` | `src/kernel/task_manager/` | 3380 | `/kapi/task-manager`, `/kapi/task-dispatcher` | Task Center | `task_manager` |
| `workflow` | `src/kernel/workflow/` | 4070 | `/kapi/workflow` | Workflow | `workflow` |
| `nfs-server` | `src/frame/nfs_server/` | 4110 | `/kapi/nfs-server`, `/nfs/v1/*`, `/ndm/*`, `/bucket/*`, `/s3/*`, `/ndn/*`, the `share.` `s3.` subdomains | Files, Preview, My Content | `nfs_server` |
| `msg-center` | `src/frame/msg_center/` | 4050 | `/kapi/msg-center` | MessageHub, My Network | `msg_center` |
| `homestation` | `src/frame/homestation/` | 4130 | `/kapi/homestation`, `/home/*` | HomeStation | `homestation` |
| `aicc` | `src/frame/aicc/` | 4040 | `/kapi/aicc`, `/kapi/aicc/openai/v1` | AI Center | `aicc` |
| `local-models` | `src/frame/local_models/` | 4140 | `/kapi/local-models`, `/kapi/local-models/v1` | Local models in AI Center | `local_models`, `model_runtime` |
| `aiworkspace` | `src/frame/aiworkspace/` | 4120 | `/kapi/aiworkspace`, the `aiws-<workspace>.` subdomains | AI Workspace | `aiworkspace` |
| `kmsg` | `src/kernel/kmsg/` | 4030 | `/kapi/kmsg` | None | `kmsg` |
| `scheduler` | `src/kernel/scheduler/` | 3400 | `/kapi/scheduler` | None | `scheduler` |
| `verify-hub` | `src/kernel/verify_hub/` | 3300 | `/kapi/verify-hub` | Login page | `verify_hub` |

"Log directory" is the directory name under `$BUCKYOS_ROOT/logs/`, and also the `--service` argument of `buckyos log`. It keeps the program name, which is not always the same as the service name; for example, the logs of `msg-center` are in `msg_center/`.

## Kernel services (summary)

The kernel is the set of services and libraries that must work before the Zone starts. Only their entry points and data locations are listed here.

| Service | What it does | Entry and port | Data | Details |
| --- | --- | --- | --- | --- |
| system-config | The Zone's KV source of truth: users, devices, services, permissions and scheduling results are all written here | 3200, `/kapi/system_config`; DID Document resolution paths `/1.0/identifiers/*`, `/.well-known/*` | `local/system_config/` | [Kernel: system-config](kernel-system-config.md) |
| scheduler | Reads the current state from system-config, derives node configs, service info, permissions and gateway configuration, and writes them back | 3400, `/kapi/scheduler` | Keeps no data of its own; all results are in system-config | [Kernel: scheduler](kernel-scheduler.md), [What drives the scheduler](flow-scheduler-loop.md) |
| node-daemon | The converging process on each node: reads this node's node config and starts or stops services, apps and containers. It also hosts the local kevent (kernel event notifications, 3181 and 3183, gateway path `/kapi/kevent/*`) and the Node Executor (the command executor on the node, 3184, listens only locally, opened only when enabled in the node settings). Before activation it serves the activation page (3182) | No kRPC service | `local/node_daemon/` | [Boot](flow-boot.md), [kevent and kmsg](flow-kevent-kmsg.md) |
| verify-hub | Unified login; issues and verifies session tokens | 3300, `/kapi/verify-hub` | `data/var/verify-hub/sessions.db` | [Permissions and privacy](permission-and-privacy.md) |
| cyfs-gateway | The Zone and node gateway: ZoneGateway (80 / 443), NodeGateway (3180), rtcp tunnels (2980) | See left | Configuration in `etc/` (`boot_gateway.yaml` and others); certificates and similar in `data/var/cyfs_gateway/` | [Kernel: cyfs-gateway](kernel-gateway.md), [rtcp](rtcp.md) |
| kmsg | The kernel's reliable message queue | 4030, `/kapi/kmsg` | `local/kmsg/` | [kevent and kmsg](flow-kevent-kmsg.md) |

system-config, node-daemon and cyfs-gateway are not among those 13 service specs: node-daemon is started by the host operating system, and system-config and cyfs-gateway are started directly by node-daemon during boot. They are the precondition for scheduling the other services.

## Frame services and other system services

The default services outside the kernel are introduced one by one below. The source of task-manager and workflow is in `src/kernel/`; the rest are in `src/frame/`.

The "Data" of each section follows the categories in [Kernel: RDB, DFS and NamedStore](kernel-storage.md):

- RDB instance: the service's relational database. The service's `user_data` partition is in `$BUCKYOS_ROOT/data/<service name>/`, and its `local` partition in `$BUCKYOS_ROOT/local/<service name>/`.
- Bucket: the namespace in which the service keeps objects; it also decides how long objects are kept. A user-level bucket ID is `user/<service name>/<user>/<bucket name>`, a Zone-level one is `zone/<service name>/_/<bucket name>`. The content itself is in the node's NamedStore (the store that keeps named objects by object ID).
- Settings: `services/<service name>/settings`, in system-config.

All relative paths below are under `$BUCKYOS_ROOT`.

### control-panel: the management entry point for users, devices, apps and Agents

control-panel is the Zone's resource management service; all write operations on users, devices, apps and Agents go through it. One logical write often has to change several system-config keys in one transaction (for example, creating a user writes `users/<uid>/settings`, `doc`, `key` and `profile` together). Keeping that in one service means clients do not each have to assemble the transaction themselves. When it accesses protected paths, it uses the caller's own token, so permissions are still judged against the caller.

It is also responsible for: installing, upgrading, uninstalling, starting and stopping apps (each installation is a resumable task in task-manager), and creating Agents from templates; the `auth.*` methods behind the login page and the single sign-on (SSO) callbacks; hosting the desktop (web UI) and saving each user's desktop state; which extension tool packages (ffmpeg, pandoc, Python and so on) the administrator enables; read-only diagnostics (system status, gateway, containers, logs, diagnostic bundles); and installing the preinstalled apps after the system starts.

Entry points:

- kRPC: `/kapi/control-panel`, port 4020. Methods are grouped by domain, such as `user.*`, `user_group.*`, `agent.*`, `apps.*`, `auth.*`, `sso.*`, `system.*`, `ext_tools.*`, `zone.*`.
- SSO paths: `/sso_callback`, `/sso_refresh`, `/sso_logout`, `/sso/oauth/*`, `/sso/did_start`, `/sso/did_callback`. The gateway always forwards these paths to control-panel.
- Static web pages: the desktop is under `/`, with its files in `bin/control-panel/web/`. The gateway hands the Zone root domain `<zone>`, as well as `www.<zone>`, `sys.<zone>`, `homestation.<zone>` and `messagehub.<zone>`, to control-panel, which returns the desktop page. The root-domain mapping is written in the shortcut `_` of `services/gateway/settings`.

Data:

- The main data is in system-config: `users/<uid>/*` (users, desktop state, app specs, Agents), and control-panel's own records `services/control_panel/*` (user invitations, external login sources, app changes and so on). It has no RDB instance.
- Local files: the state of external account login (OAuth) in `data/var/control-panel/oauth.sqlite`, and the cache of the configuration subscription in `data/var/control-panel/config_feed/`; the user's desktop folder `data/home/<user>/Desktop/`, whose shortcuts (`.lnk`) and widgets (`.widget`) are written by control-panel.
- Buckets: `user/control-panel/<user>/wallpapers` (desktop wallpapers); the Zone-level `packages` and `package_objects` (packages and metadata objects of installed apps), `agent_templates` (Agent templates installed from the command line), and `pikg_staging` (packages staged before installation, kept for 1 day).

Command line: `buckyos app` (apps), `buckyos agent` (Agents), `buckyos runtime` (runtimes for Agents), `buckyos ext-tools` (extension tools), `buckyos executor` (lightweight devices and executors), `buckyos log` (system logs), `buckyos diagnostic` (diagnostic bundles) and `buckyos system` (system status and version) are all answered by control-panel.

### repo-service: this Zone's package repository

repo-service is the Zone's local node in the Content Network (the network for publishing, collecting and spreading content). It records which named objects this Zone knows about (collected), which it actually holds (pinned), and the source, collection, download and installation proofs of each piece of content. It only keeps local records; it does not handle network transfer.

Its most direct use for users today is the "shelf": the administrator puts their own `.pikg` packages (BuckyOS's package format) into this Zone's Repo, to be used when installing apps and enabling extension tools. When the App's DID is a name of this Zone, publishing also publishes the App DID: control-panel signs the AppDoc with the Zone's OOD key and registers it with this Zone's DID resolver, so other Zones can check who published a package of it. Taking a package off the shelf only unpins it; it does not affect installed copies or the App DID.

- Entry: `/kapi/repo-service`, port 4000. Methods include `store`, `collect`, `pin`, `unpin`, `add_proof`, `resolve`, `list`, `serve` and others.
- Data: RDB instance `repo-service-main` (`data/repo-service/repo-service-main.db`); the pinned content itself is retained by the Zone bucket `zone/repo-service/_/packages`.
- Interface: packages are published and unpublished in the desktop's App Service, which writes to repo-service through control-panel.
- Command line: `buckyos app publish`, `app published`, `app unpublish` (the shelf); `buckyos ext-tools import` (puts a built extension tool package into the Repo).

### task-manager: unified tasks

Installing an app, an Agent handling one round of conversation, one workflow run, and a notification waiting for the user's confirmation are all asynchronous work. task-manager gives them one abstraction, the Task: from acceptance to completion, a piece of work is always the same object, and its ID does not change when it changes executor, waits for authorization or pauses. Interfaces and the command line can therefore list, wait for, cancel and retry all kinds of work the same way.

The same process also hosts the Task Dispatch Center: executors register in advance the task types they can handle, and the dispatch center actively hands tasks to them according to those registrations (offer first, then activate). Executors do not poll or grab tasks.

- Entry: `/kapi/task-manager` (tasks) and `/kapi/task-dispatcher` (dispatch), both on port 3380. Task changes emit kevents (`/obj/taskmgr/<task_id>/changed` and others), but events only speed things up; the database is the source of truth.
- Data: the RDB instance `task-mgr-main` has two partitions, split by the task's storage domain: user tasks are in `data/task-manager/task-mgr-main.db`, system tasks in `local/task-manager/task-mgr-main.db`, and a task tree lives in only one partition. The dispatch center's RDB instance `task-dispatcher-main` is in `local/task-manager/task-dispatcher-main.db`.
- Interface: the desktop's Task Center (`/taskcenter`).
- Command line: `buckyos task list`, `task get`, `task wait`, `task cancel`, `task retry`.

### workflow: workflow orchestration

workflow is an orchestrator: give it a workflow definition (a template written in a DSL) and an input, and it creates a Run and advances it step by step according to the dependencies. Concrete capabilities are called through adapters to other services (such as `service::aicc.*`). Each Run and its steps are synchronized into a task tree in task-manager, and the tasks are authoritative for state and errors.

The service has built-in read-only system definitions `media.understand` and `media.page`. `media.understand` is what Agents use to understand a media file: it checks the file against the model it is meant for and returns either one file the model can take (the original, a resized image, a converted recording, a transcript, a PDF converted from an Office document) or a folder (PDF pages as text and images, a long recording in transcribed segments, a video as transcribed speech and frames). `media.page` turns web pages into PDFs or images. Results are cached per step, so the same conversion is done only once.

workflow also manages scheduled tasks (`cron`, `once`, `run_every`): on each trigger, it creates a child task under the schedule's root task and hands it to the service that owns that task type. Schedules and trigger records are both kept in task-manager.

- Entry: `/kapi/workflow`, port 4070.
- Data: `data/srv/workflow/workflow.db` (step cache index, service start generation, records of what is executing); the buckets `zone/workflow/_/artifacts` (conversion outputs, kept for 30 days) and `zone/workflow/_/scratch` (inputs frozen at run time, kept for 7 days); function objects and result objects are in NamedStore.
- Interface: the desktop's Workflow.
- Command line: there is no dedicated subcommand. The state of a Run can be checked with `buckyos task`.

> **Planned (partly implemented):** The design requires workflow definitions, Run node outputs and event streams to be persisted, so that the service can resume unfinished Runs from persistent data after a restart. Currently only the step cache index and execution records are written to `workflow.db`, and scheduled tasks are kept in task-manager; definitions submitted by users and the event streams of Runs are kept only in process memory and are lost when the service restarts. System definitions are reloaded at each start.

### nfs-server: files and objects

nfs-server is the Zone's file service. Through NFSP (NamedFileSystem Protocol, BuckyOS's file protocol), it serves `$BUCKYOS_ROOT/data/` as `cyfs:///`: each visible top-level directory under `data/` (`home/`, `srv/` and so on) is an export root. Each request first has the caller's session token checked, then is authorized against the path's access control: the Zone owner has all permissions, users manage their own `home/<user_id>`, other paths depend on grant records, and anonymous access only reaches public content.

Besides files, nfs-server also hosts the object data plane:

- Upload: files and directories are uploaded through `/ndm/*`, and the result is named objects.
- Buckets: it manages the buckets of all services and apps, including the `bucket.*` methods, the data plane `/bucket/v1/<bucket_id>/<key>` and the S3-compatible interface (`https://<zone>/s3` or `https://s3.<zone>`).
- Cross-Zone reads: `/ndn/<obj_id>` reads by object ID, read-only, for public content and shares that carry a token.
- Share links: the `share.*` methods; links are at `share.<zone>/s/<token>`.
- Preview renditions and thumbnails, and periodic collection of objects that no bucket or lease retains.

Entry points: `/kapi/nfs-server` (kRPC), plus the Zone-level paths `/nfs/v1/*`, `/ndm/*`, `/bucket/*`, `/s3/*`, `/ndn/*`, `/kapi/dfs/*`, and the subdomains `share.<zone>` and `s3.<zone>`. The service listens only on `127.0.0.1:4110`. NFSP and `/ndn/` are general cross-Zone protocols, so they are not placed under `/kapi/<service name>`.

Data:

- `data/.fsdb/`: the file metadata database, copy tasks, upload sessions and the staging directory. It starts with `.`, so it does not appear in the exported directories.
- RDB instance `bucket-index` (`data/nfs-server/bucket-index.db`): the index of all buckets in the Zone.
- Zone buckets: `shares` (snapshots of shares), `preview-cache` (preview renditions), `public-objects` (public objects), `public-cache` (cached public content from elsewhere, can be evicted at any time).
- Settings: `services/nfs-server/settings`.

Interface: the desktop's Files, Preview and My Content (your own shares); the Storage page of Settings can trigger a collection immediately.

Command line: `buckyos bucket` (reading and writing buckets, S3 keys), `buckyos share` (share links).

### msg-center: the message center

msg-center is a store-and-forward personal messaging system addressed by DID (decentralized identifier). It is closer to email upgraded for personal servers and Agents than to an instant messaging server. Reliability comes before throughput: a message is first persisted as an immutable object, then delivered according to fixed rules; failures can be retried, and after a restart or a network outage the system recovers from persisted state. Online connections and event pushes are only speed-up signals.

Its responsibilities include:

- Inboxes, outboxes and delivery queues, including delivery to other Zones. The "conversations" seen in the interface are views derived from these records and can be rebuilt at any time.
- Contacts and friend requests.
- Groups: self-host groups hosted by the group owner's Zone.
- System notifications: other services send notifications to users with `notify.*`; a notification that needs the user's answer is also a task in task-manager.
- External message channels: for example the Telegram tunnel, configured by `telegram_tunnel` in `services/msg-center/settings`.

Entry: `/kapi/msg-center`, port 4050. Method groups include `msg.*`, `contact.*`, `group.*`, `notify.*` and others. For the subdomain `messagehub.<zone>`, control-panel returns the desktop page; it is used as a separate origin for MessageHub, for example `/messagehub/guest`, which guests reach through a share link.

Data:

- RDB instance `msg-center-main` (`data/msg-center/msg-center-main.db`): mailbox records, delivery records, contacts, groups and various indexes.
- Buckets: `zone/msg-center/_/messages` (message objects), `zone/msg-center/_/attachments` (attachments), `user/msg-center/<user>/collected` (attachments the user has saved).

Interface: the desktop's MessageHub (`/messagehub`) and My Network (contacts, friends, groups).

Command line: `buckyos` has no dedicated subcommand.

For how to develop extensions for self-host groups, see [Self-host group extensions](../sdk/app-self-host-group.md).

### homestation: personal home page and feed

homestation is the backend of HomeStation: each user's feed, delivery inbox and reading pipeline. One service serves all users in the Zone. Each user has their own home page `https://<zone>/home/<user>`, where they publish content and follow other publishers (users in another Zone, or RSS and web sources); the content received is filtered into a reading list. The Zone also has an aggregate list `/home/~zone`. It signs for all users with the OOD's device key, and reads users' contacts from msg-center.

- Entry: the Zone-level protocol path `/home/*` (home pages, feeds, entries, objects, comments, delivery endpoint), authenticated by the service itself; the user's own kRPC goes through `/kapi/homestation` (the `portal.*` methods are open to anyone). Port 4130.
- Data: RDB instance `homestation-main` (`data/homestation/homestation-main.db`), one database shared by all users; each user has a set of buckets `user/homestation/<user>/<bucket name>`, which keep published content, copies of followed content, derived files, unpublished uploads (`scratch`, kept for 7 days) and the reading source library maintained by the Agent (`spider`); settings `services/homestation/settings`.
- Interface: the desktop's HomeStation (`/homestation`); `homestation.<zone>` opens the Zone's default feed through the desktop.
- Command line: `buckyos` has no dedicated subcommand.

### aicc: the AI entry point

AICC (AI Compute Center) is the Zone's unified AI entry point. Apps and Agents call AICC by "usecase" (such as `llm.summarize` or `embedding.text`); AICC picks the provider (the party that serves model calls, a cloud service or a local model) and the model, executes the request, normalizes the result, records usage and bills it in AI credits. A few behaviors to know first:

- The mapping from usecase to model is decided by the usecase table, which can be set at three levels: Zone, routing group and user. When a call fails, by default it does not switch to another model or provider; it switches once only if the usecase has a "when unavailable" policy set.
- Besides kRPC, AICC offers an OpenAI-compatible interface `/kapi/aicc/openai/v1` (`/chat/completions`, `/models`, `/embeddings`), authenticated with API tokens starting with `bkai_`, for software that does not know BuckyOS or for another Zone's AICC.
- Metadata such as models and providers comes from a signed configuration subscription: the system ships one preinstalled, overlaid with subscription sources and local settings, and the result is cached in `data/aicc/config_feed/`.

Entry: `/kapi/aicc`, port 4040.

Data:

- RDB instance `aicc-usage-log` (`data/aicc/aicc-usage-log.db`): usage events, execution records, credit accounts and ledger, policies, routing groups, prices, API tokens, personal voices.
- Per-user buckets `user/aicc/<user>/outputs` (generated files, kept for 7 days) and `inputs` (resources carried by requests, kept for 1 day).
- Settings `services/aicc/settings`: provider instances, routing and so on.

Interface: the desktop's AI Center ("Providers", "Models", "Routing management", "Usecases", "Usage", "Quota policies", "AI Credit", "Price list" and other pages).

Command line: `buckyos ai`, including `ai providers`, `ai routing`, `ai usecase`, `ai usage`, `ai credit`, `ai token` and others.

For AICC's place in the AI OS, see [AI OS overview](aios-overview.md).

### local-models: local models

local-models lets the Zone run models on its own hardware. A local model has two parts:

- The weights model (one quantization variant of a model) is a standard App of type `model`, installed and uninstalled like any other app.
- The inference engine (llama.cpp's `llama-server`, and also mlx on Apple Silicon) is provided by the extension tool package `ext-model-loader` and downloaded only when a node needs it.

An instance of a model App is "an engine process plus weights" on some node. It takes a reservation from that node's memory pool; the scheduler allocates it and node-daemon starts it. The local-models service itself manages the catalog and run settings of installed models, on-demand loading and idle exit, and the inference entry point: when a model is not running, the entry point first requests resources, waits for the instance to start, then forwards. A model gives up its resources only when it has been idle past its timeout and another model is waiting on the same memory pool. AICC treats it as an ordinary provider named `local`; exact model names look like `qwen3.5-4b@local`.

Entry points:

- Inference: `/kapi/local-models/v1`, Bearer authentication (the key is in the service settings and used by AICC). `GET /models` lists installed models; other paths (such as `/chat/completions`, `/embeddings`) find the model by the `model` in the request body and forward the request as-is to its engine instance, with no protocol conversion. Engine processes listen only on `127.0.0.1`, on ports allocated by the scheduler.
- Management: kRPC on `/kapi/local-models`, such as `hardware.get`, `catalog.list`, `deploy.options`, `model.list`, `model.set`, `model.load`, `model.unload`; all except `model.list` are open only to administrators. The service listens only on `127.0.0.1:4140`.

Data:

- No database. Which models are installed is given by the Apps of type `model` in system-config; settings are in `services/local-models/settings`.
- Weights are in `data/cache/local-models/weights/<content ID>/`: they go in the cache partition because they can be downloaded again at any time. They are also registered in the node's NamedStore, so they do not take a second copy on disk. Engines are under the extension tools' `tools/online/<online item>/` and are not deleted when a model is uninstalled.
- The node-side runtime state is in `local/model_runtime/`; engine logs are in `logs/model_runtime/<model AppId>.log`.

Interface: the Local models page in the desktop's AI Center.

Command line: model Apps are installed, uninstalled and viewed with `buckyos app`, like other apps (`app list` lists Apps of type `model`).

### aiworkspace: AI workspace

aiworkspace is the backend of AiWorkspace (a structured workspace that people and Agents edit together). A workspace contains canvases, tables, rich text and various controls. The service saves documents and their full history, validates and applies each commit, manages sharing and permissions, manages the template library and extension controls, and orchestrates runs of wish blocks (cells where you write a request, which an Agent carries out and writes the result back into).

The service itself does not call models or run programs: each step of a wish block is carried out on an executor (a browser or an Agent). The service hands over the budget and context and takes back the result; permissions and billing follow the party that actually executes.

- Entry: `/kapi/aiworkspace`. The service listens only on `127.0.0.1:4120`, and checks the session token of each request itself. Each workspace also has its own origin `aiws-<workspace ID>.<zone>`, which aiworkspace also answers.
- Data: under `data/aiworkspace/`. Each workspace has a directory `workspaces/<workspace ID>/`, in which `doc.sqlite` is the exportable document itself, and `local.sqlite` holds the grants, locks and run records that are not exported. Deleted or replaced workspaces are kept in `trash/` for 30 days. Resources, snapshots and version objects are in NamedStore, retained by each user's buckets `user/aiworkspace/<user>/assets` and `objects`; packages of the control library are in the `library` bucket, and export files in the `exports` bucket (kept for 7 days). Settings are in `services/aiworkspace/settings`.
- Interface: the desktop's AI Workspace (`/workspace`).
- Command line: `buckyos aiws`, which can find and read workspaces by path, query tables with SQL, write content, and manage templates and extension controls. Agents also use it to claim and run wish blocks.

For the concepts and model of workspaces, see [AiWorkspace](aiworkspace.md).

### OpenDAN: the Agent runtime

OpenDAN is the Agent runtime, not a global service. Each Agent is a separate app built from an Agent template (such as Jarvis): its AppId is the AgentId, and its instance is `<agent_id>@<owner>`. When an Agent is created, control-panel builds the app from the template and installs it for the creator; node-daemon then starts it, usually running the `opendan` program in a container. One `opendan` process hosts only one Agent and its Agent Sessions (the execution unit in which an Agent handles one piece of work). The Agent kernel is in libraries such as `libopendan`; see [xllm: Agent Runtime](xllm-agent-runtime.md) and [Agent Session](agent-session.md).

- Entry: each Agent's kRPC is at `/kapi/<agent_id>`, and the gateway forwards it to that Agent's process according to the service discovery table. An Agent's own web interface, like a normal app's, is under the subdomain assigned when the built app is installed (for the assignment rules, see [App layer: app categories](app-layer.md)). The program and web files are installed in `bin/opendan/`.
- Data: the AgentRoot (templates, Sessions, memory, workspaces and installed skills) is in `data/home/<owner>/agents/<agent_id>/`; the Agent's records are in system-config at `users/<owner>/agents/<agent_id>/spec`, `settings`, `profile`, `info`; files produced by the Agent are bound in the bucket `user/<agent_id>/<owner>/artifacts`.
- Interface: the desktop's My Agent (create and enter your own Agent), Users & Agents, and Agent Browser; conversations with Agents are in MessageHub.
- Command line: `buckyos agent` (list, view and configure Agents, through control-panel), `buckyos skill` (the Agent's skills, calling that Agent's `/kapi/<agent_id>` directly), `buckyos runtime` (the runtimes the Agent can use).

## System apps

### Desktop (web UI)

The BuckyOS desktop opened in a browser is also the Zone's control panel. Its source is in `src/frame/desktop/`; after the build it is installed to `bin/control-panel/web/` and served by control-panel. It is not a separately installed App but a set of built-in interfaces, each calling its own service:

| Desktop interface | Main backend |
| --- | --- |
| My Agent, Agent Browser | control-panel, OpenDAN |
| MessageHub, My Network | msg-center |
| AI Workspace | aiworkspace |
| AI Center | aicc, local-models |
| HomeStation | homestation |
| Files, Preview, My Content | nfs-server |
| App Service | control-panel, repo-service |
| Settings, Users & Agents, Diagnostics | control-panel (Settings also writes the settings of each service) |
| Task Center | task-manager |
| Workflow | workflow |

Each built-in interface can also be opened as a standalone page: `/messagehub`, `/homestation`, `/workspace` and `/taskcenter` have dedicated addresses, and the others are at `/app/<interface ID>` (such as `/app/settings`). The desktop also provides the login page `/login`, and system dialogs `/sysdlg/*` for other apps to call (choosing files, installing apps, sharing, adding friends and so on).

### Preinstalled apps

`pre_install_apps` in `system/install_settings` lists the apps installed with the system. Their packages are under `data/cache/`, and control-panel installs them through the normal app flow once the system services are ready:

- Text editor (Text Editor, `text-editor.buckyos.bns.did`): a static web app, served directly by the gateway at `text-editor.<zone>`. When a user's desktop folder is first created, a shortcut to it is placed there. Source in `src/apps/text_editor/`.
- Systest (BuckyOS System Test, `buckyos-systest.buckyos.bns.did`): a script host app that runs in the app environment started by node-daemon, used to check whether system capabilities such as app identity, the gateway, kevent and tasks work. Source in `src/apps/sys_test/`.

For the differences between app types, see [App layer: app categories](app-layer.md).

### The Jarvis Agent template

`agent_templates` in `system/install_settings` lists the built-in Agent templates; currently this is Jarvis (`jarvis.buckyos.bns.did`, package under `data/cache/`). A template is only used to create Agents and is never installed as a running instance itself. Templates that users install from the command line are kept in control-panel's `agent_templates` bucket. The template's source is in `src/apps/jarvis_agent/`.

### Activation page

When a node is not yet activated (bound for the first time to an owner, an identity and a domain name), node-daemon serves the activation page on port 3182. The page files are in `bin/node-active/`, and the source in `src/kernel/node_active/`. It is no longer needed once activation is done.

## Programs installed with the system but not run by default

A few more programs under `$BUCKYOS_ROOT/bin/` are installed with the system but are not among the scheduler's default services:

- `smb-service`: shares the Zone's files over SMB. The program is installed, but the scheduler does not generate a service spec for it, so it does not run by default.
- `node-updater`: checks, migrates, backs up and restores this machine's BuckyOS data; called during installation and upgrade. For usage, see [Key data, backup and restore](../sdk/enterprise/backup-and-key-data.md).
- `buckyos-agent-daemon`: an executor that runs on Linux, macOS or Windows computers that are not Zone nodes, letting Agents run commands and work with files on that computer. Its connection address is issued by the Zone (Settings in the desktop, or `buckyos executor`).
- `buckyos`: the command-line tool; all the `buckyos <module>` commands mentioned in this article are this tool.

## Checking service status

The commands below are all read-only and run on a node with BuckyOS installed (the program is `$BUCKYOS_ROOT/bin/buckyos`). Without another identity, it uses this machine's device identity; when run in a script (non-interactively), add the global option `--yes` to confirm this, otherwise it reports `CONFIRMATION_REQUIRED`. For connecting to a Zone as a user from a development machine, see [Setting up the development environment](../sdk/dev-environment.md#connecting-the-cli-to-a-zone).

```bash
# Overall Zone status, service keys registered in system-config, system version
buckyos --yes system status
buckyos --yes system info

# Services registered in system-config, and one service's spec, service discovery result and instances
buckyos --yes system-config list services
buckyos --yes system-config get services/aicc/spec
buckyos --yes system-config get services/aicc/info
buckyos --yes system-config list services/aicc/instances

# Services that have logs, and log queries by service
buckyos --yes log services
buckyos --yes log query --service msg_center --level error --limit 100
buckyos --yes log tail --service aicc
```

A few notes:

- The `services` of `system status` are only the key names under `services/` in system-config, and `status` is currently always `unknown`; it does not reflect whether a service is running. When CPU, memory, disk or swap usage exceeds 85%, it is listed in `warnings` and `state` becomes `warning` (above 95% it is `critical`).
- Which nodes a service actually runs on, and on which ports, is given by `node_list` in `services/<service name>/info`.
- Besides the services described here, `system-config list services` also lists app instances (`<AppId>@<user>`, local models among them), the gateway settings `gateway`, and control-panel's own records `control_panel`.
- `log tail` keeps printing new log entries; press Ctrl-C to stop.

In the development environment, `uv run src/check.py` in the repository root checks the activation state, key processes and ports (gateway 80 and 3180, system-config 3200, verify-hub 3300, control-panel 4020, workflow 4070); see [Setting up the development environment](../sdk/dev-environment.md).

## Implementation

- `src/kernel/scheduler/src/main.rs`: generates the initial system-config at startup and adds each default service in turn
- `src/kernel/scheduler/src/system_config_builder.rs`: specs, ports, RDB instances, bucket declarations and default settings of each default service
- `src/kernel/scheduler/src/system_config_agent.rs`: the gateway's service discovery table and subdomain mappings (`sys`, `www`, `homestation`, `messagehub`, `share`, `s3`, `aiws`, apps and Agents), and the services' `kernel` group in the permission policy
- `src/kernel/scheduler/src/scheduler.rs`: node selection for service instances
- `src/rootfs/etc/boot_gateway.yaml`: the gateway's routing rules, mapping `/kapi/<service name>` and Zone-level paths to services
- `src/rootfs/etc/scheduler/boot.template.toml`: `system/install_settings` (preinstalled apps, Agent templates) and gateway shortcuts
- `src/bucky_project.yaml`: build modules and the directories installed under `bin/`
- `src/kernel/buckyos-api/src/`: constants for each service's name, port, RDB instances and bucket declarations (`control_panel.rs`, `repo_client.rs`, `task_mgr.rs`, `task_dispatcher.rs`, `workflow_service.rs`, `nfs_share.rs`, `bucket_client.rs`, `msg_center_client.rs`, `homestation_client.rs`, `aicc_client.rs`, `aicc_usage_log.rs`, `local_models.rs`, `aiworkspace_client.rs`, `msg_queue.rs`, `kevent_client.rs`, `node_executor.rs`, `lib.rs`)
- `src/kernel/buckyos-api/src/runtime.rs`: conventions for service data directories, and reporting of service instance state (`services/<service name>/instances/<node>`)
- `src/kernel/node_daemon/src/kernel_mgr.rs`, `service_pkg.rs`: start services from `bin/<service name>/`
- `src/kernel/node_daemon/src/active_server.rs`: the activation page (3182)
- `src/kernel/node_daemon/src/node_executor_host.rs`: Node Executor (3184)
- `src/kernel/node_daemon/src/model_runtime/`: local model engine processes
- `src/kernel/sys_config_service/`: system-config
- `src/kernel/verify_hub/`: verify-hub
- `src/kernel/kmsg/`: kmsg
- `src/kernel/kevent/`: kevent
- `src/kernel/task_manager/`: task-manager and the Task Dispatch Center
- `src/kernel/workflow/`: workflow; `src/kernel/workflow/src/system_defs.rs` is the built-in `media.*` definitions, `state.rs` the in-process state of definitions and Runs, `persistence.rs` the `workflow.db`, `scheduled_task_manager.rs` the scheduled tasks
- `src/frame/control_panel/`: control-panel; `pre_install_reconciler.rs` installs the preinstalled apps, `agent_mgr.rs` creates Agents, `app_shelf.rs` is the shelf, `ext_tools_mgr.rs` the extension tools, `desktop_folder.rs` the desktop folder, `dashboard.rs` is `system.status`
- `src/frame/repo_service/`: repo-service
- `src/frame/nfs_server/`: nfs-server
- `src/frame/msg_center/`: msg-center
- `src/frame/homestation/`: homestation
- `src/frame/aicc/`: AICC; `src/frame/aicc/src/protocol_server/` is the OpenAI-compatible interface
- `src/frame/local_models/`: local-models
- `src/frame/aiworkspace/`: aiworkspace
- `src/frame/opendan/`: OpenDAN (Agent Loader); `src/frame/lib_opendan/`: the Agent kernel library
- `src/frame/smb_service/`: smb-service
- `src/kernel/node_updater/`: node-updater
- `src/kernel/buckyos_agent_daemon/`: buckyos-agent-daemon
- `src/frame/desktop/`: the desktop (web UI); `src/app/registry.tsx` is the built-in interfaces, `src/models/desktopFolder.ts` the default desktop, `src/app/standalone/address.ts` the standalone page addresses
- `src/kernel/node_active/`: the activation page
- `src/apps/text_editor/`, `src/apps/sys_test/`, `src/apps/jarvis_agent/`: the preinstalled apps and the Jarvis template
- `../buckyos-websdk/cli/modules/`: the modules of the `buckyos` command line

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [Control Panel Service](../design/control_panel/Control_Panel_Service.md), [Control Panel Durable Data Schema](<../design/control_panel/Control Panel Durable Data Schema.md>)
- [RepoService technical requirements](<../design/repo_service/Repo v2.md>), [Repo Service Durable Data Schema](<../design/repo_service/Repo Service Durable Data Schema.md>)
- [TaskMgr 2.0](<../design/task_mgr/task-mgr 2.0.md>), [Task Dispatch Center](../design/task_mgr/task_dispatch_center.md)
- [Workflow Service](<../design/workflow/workflow service.md>), [Workflow timed triggers and scheduled task management](../design/workflow/workflow的定时触发器和计划任务管理.md)
- [Share Durable Data Schema](<../design/nfs_server/Share Durable Data Schema.md>), [Bucket design](<../design/arch/应用对象桶 Bucket 设计.md>)
- [MessageCenter design](<../design/message_hub/Message Center.md>), [Message Center Durable Data Schema](<../design/message_hub/Message Center Durable Data Schema.md>), [System Notify](<../design/message_hub/System Notify.md>)
- [HomeStation architecture](<../design/homestation/BuckyOS HomeStation 架构设计.md>), [HomeStation protocol and implementation](<../design/homestation/HomeStation 协议与实现.md>), [HomeStation Durable Data Schema](<../design/homestation/HomeStation Durable Data Schema.md>)
- [AICC service design](../design/aicc/AICC.md), [AICC API design](../design/aicc/aicc_api设计.md), [Local models](../design/aicc/local_models.md)
- [AiWorkspace Durable Data Schema](<../design/workspace/BuckyOS AiWorkspace Durable Data Schema.md>)
- [Responsibilities of the App infrastructure](<../design/app_service/BuckyOS App基础设施职责边界.md>), [App installation flow](<../design/app_service/BuckyOS App安装流程.md>)
- [verify-hub](../design/arch/verify-hub/verify-hub.md)
