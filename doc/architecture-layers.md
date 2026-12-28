<!-- source: doc/zh_CN/architecture-layers.md blob: f3995bcd0cf1567b7a938c2314305fe09d373cb8 -->
# Layered design

This article covers which layers BuckyOS is made of, what goes in each layer, how the layers depend on each other, and the design principles behind this division. It is for developers who want to contribute code to BuckyOS or to understand the system's internal structure. After reading it, you will be able to put a component in the right layer, know where its source code is and who starts it at run time, and follow the links to the detailed article on each kernel component.

## Four layers and the direction of dependency

From bottom to top, BuckyOS is divided into the protocol layer, the kernel, frame services and the app layer. Dependencies only point downward: an upper layer can call a lower layer (it can also skip layers, for example an app reading and writing its own settings in system-config directly), and a lower layer does not depend on an upper one.

```mermaid
flowchart TB
  A["App layer: web, dapp, Agent, model and other apps, plus extension packages such as aiws, skill and extension tools"]
  F["Frame services: AICC, msg-center, nfs-server, repo-service, aiworkspace, control-panel and others"]
  K["Kernel: node-daemon, cyfs-gateway, system-config, scheduler, verify-hub, storage, kRPC / kevent / kmsg"]
  P["Protocol layer: DID, BNS, rtcp, CYFS"]
  A --> F
  F --> K
  K --> P
```

| Layer | Question it answers | Source code | Run-time form |
| --- | --- | --- | --- |
| Protocol layer | How identities, names, connections and content are expressed and verified between Zones | Four sibling repositories: buckyos-base (DID, name resolution, kRPC), BNS, cyfs-gateway (rtcp, gateway), cyfs-ndn (CYFS, NamedStore) | Linked as libraries into the kernel and the gateway; services such as SN and BNS run outside the Zone |
| Kernel | How a Zone starts, stores state, schedules and authenticates | `src/kernel/`; the gateway is in the cyfs-gateway repository | node-daemon and cyfs-gateway on each node; system-config, the scheduler, verify-hub and others on the OOD |
| Frame services | General capabilities shared by many apps and users | `src/frame/` | Host processes started by node-daemon, one per Zone |
| App layer | What the user has installed | `src/apps/` (built-in packages); third-party apps live in their own repositories | Containers, host processes, static files served by the gateway, or extension packages installed into a service |

`src/readme.md` writes the direction of source dependencies as "dapp → frame (services) → kernel services → kernel modules". The Cargo dependencies show this direction: the services under `src/frame/` depend on `src/kernel/buckyos-api`, and some also depend on kernel libraries such as `config_feed` and `kmsg`; the core kernel services `system_config`, `scheduler` and `verify_hub` depend only on `buckyos-api`.

Although `buckyos-api` lives under `src/kernel/`, it is a library shared by all layers: it contains the service runtime (login, service discovery, token renewal), types shared across services, and the client of every system service, including the clients of frame services (for example `aicc_client.rs` and `msg_center_client.rs`). So "a lower layer does not depend on an upper one" describes the relationship between services and processes: the Zone's startup, login and scheduling do not depend on any frame service (a few add-on features in the kernel do call frame services, for example node-daemon fetching packages from repo-service when it installs extension tools); interface definitions are kept together in one shared library so that every layer can use them.

There are currently two exceptions, both utility modules in the kernel directory that depend on libraries in `src/frame/`:

- The Node Executor embedded in node-daemon (`src/kernel/node_executor/`) executes authorized Agent commands on the node, and reuses `agent_tool`, `llm_context` and `libopendan`.
- node-updater (`src/kernel/node_updater/`) has to read out the data each service stores and check its format before upgrades, backups and restores, so it links the data-reading code of services such as aicc, nfs-server and homestation.

## Protocol layer

The protocol layer is the set of conventions that must also hold between Zones, and between a Zone and the outside world. It does not belong to any one Zone; services such as SN and BNS, and other Zones, all work according to these protocols. The implementation lives in four sibling repositories, which BuckyOS uses as libraries.

### Protocols of the Free Internet

"Free Internet" means that ordinary people can own their identities, services and data without depending on a platform. That takes three things:

- DID: decentralized identifier. Owners, devices, Zones, Agents and apps all have DIDs, commonly of the form `did:web:…` or `did:bns:…`. Resolving a DID gives a DID Document, which contains public keys and the information needed for boot. Most `UserConfig` and `DeviceConfig` in the code are DID Documents. Implemented in `src/name-lib/` and `src/name-client/` in the buckyos-base repository.
- BNS: the decentralized name system of BuckyOS. Names and public keys are recorded in an on-chain contract, and DIDs of the form `did:bns:` are resolved through it. Implemented in the `bns-*` components of the BNS repository.
- rtcp: a tunnel protocol authenticated by device DIDs. The two ends set up an encrypted connection with their own DIDs and private keys, and can cross NAT through a relay. Services can therefore speak plain HTTP and leave identity checks and encryption to the tunnel. Implemented in `src/components/cyfs-gateway-lib/src/rtcp/` in the cyfs-gateway repository.

See [Protocol layer: the Free Internet](protocol-open-internet.md) and [rtcp: TLS based on DIDs](rtcp.md).

### Content Network: CYFS

CYFS is the content network protocol of BuckyOS. Content is represented as named objects; an object ID is computed from the content, so whoever has an object can verify, without going online, that it has not been altered. The storage that keeps objects by object ID is called NamedStore. Package distribution in BuckyOS is built on it: an app's AppDoc and each of its sub-packages are identified by object ID, and installation fetches content by object ID and verifies it chunk by chunk. Implemented in the cyfs-ndn repository (`src/ndn-lib/`, `src/named_store/`, `src/cyfs/`).

See [Protocol layer: (Agent) Content Network](protocol-content-network.md) and [CYFS protocol: the new Content Network](cyfs-protocol.md).

## Kernel

The kernel is what must work before a Zone can run; everything else is built on it. The criterion in `src/readme.md` is: every service that must work before the Zone starts goes in `src/kernel/`. Kernel services are processes that node-daemon starts directly on the host; in the permission policy they belong to the `kernel` group and have all permissions except for a few items denied one by one.

At the core of the kernel is a control loop:

```mermaid
flowchart LR
  SC[("system-config")]
  S["scheduler"]
  ND["node-daemon (each node)"]
  GW["cyfs-gateway (each node)"]
  RUN["service and app instances"]
  SC -- "reads current state" --> S
  S -- "writes back derived results" --> SC
  SC -- "this node's node_config" --> ND
  ND -- "deploys, starts and stops" --> RUN
  ND -- "applies gateway configuration" --> GW
  RUN -- "reports instance info" --> SC
```

There is no direct command channel between the scheduler and node-daemon; they cooperate only through the state in system-config. The sections below describe each component's role and how the components relate to each other.

### node-daemon

The first process on each node, started as a system service of the host. Before the node is activated, it provides the activation service (port `3182`, with the `node_active` page); after activation, it first starts the local cyfs-gateway, and on an OOD also starts system-config, then enters its main loop: it reads `nodes/<node>/config` and deploys, starts and stops system services and apps on the local machine until the actual state matches that configuration, and meanwhile reports the local device information.

node-daemon also provides the kevent service on the local machine and embeds the Node Executor, which executes authorized Agent commands on this node. For the startup process, see [Kernel flow: boot](flow-boot.md).

### cyfs-gateway

The network kernel of each node, in a separate repository. On each node it acts as the NodeGateway and provides the single entry point `http://127.0.0.1:3180`: a caller accesses `/kapi/<service_name>`, and the gateway, following the service info, sends the request directly to a local instance or forwards it through an rtcp tunnel to another node. On the OOD (or on a dedicated gateway node) it also acts as the ZoneGateway, handling public access, TLS termination and routing by subdomain.

The gateway's configuration is not written by hand: the scheduler derives configuration such as `nodes/<node>/gateway_config` and `nodes/<node>/gateway_info` and writes it into system-config, and node-daemon fetches it and hands it to the local gateway. See [Kernel: cyfs-gateway](kernel-gateway.md).

### system-config

The Zone's KV source of truth, running on the OOD on port `3200`. Users, devices, service specs, app specs, permission policies and scheduling results are all stored here as key-value pairs; it is the system's core database, not just a configuration center. Data falls into four categories: Info reported at run time, Settings that users can adjust, Config built by the system, and Doc, which has an issuer and can be verified.

The current implementation is a single process with local storage (sled). See [Kernel: system-config](kernel-system-config.md).

> **Planned:** With multiple OODs, system-config is replicated across 2n+1 OODs, providing cross-node consistency and failover. This is not implemented yet.

### Scheduler

A deterministic state deriver (`scheduler`). It reads the current state of the system from system-config, derives the instances each node should run (`nodes/<node>/config`), how each service can be reached (`services/<service>/info`), the permission policy (`system/rbac/policy`) and the gateway configuration, and writes them back to system-config in one transaction. Before each round of derivation, it compares with the snapshot saved by the previous round (`system/scheduler/snapshot`) and writes nothing if nothing has changed.

When a Zone starts for the first time, the scheduler runs once in bootstrap mode, writing `boot/config`, the `services/<service>/spec` of each system service and the initial permission policy. See [Kernel: scheduler](kernel-scheduler.md) and [Kernel flow: what drives the scheduler](flow-scheduler-loop.md).

### verify-hub

The service for unified login and for issuing session tokens. Users log in with a password or a signature; when system services and apps start, node-daemon signs a login credential with the local device's private key and hands it to the process, which exchanges it with verify-hub for a session token and renews the token before it expires.

Permission checks are not done in verify-hub. The permission policy generated by the scheduler is stored in `system/rbac/policy`; each service loads the policy with `buckyos-api` and checks every request itself. See [Permissions and privacy](permission-and-privacy.md).

### Storage

The kernel provides three kinds of storage:

- RDB instances: relational database instances (SQLite or PostgreSQL) that services and apps declare in their specs. At run time, the location of the database file is computed from the declared partition; the service does not decide where its database lives.
- NamedStore: keeps named objects by object ID, under `$BUCKYOS_ROOT/storage/`; packages and the contents of buckets are stored here.
- DFS: a file tree for data that needs folder semantics (user files, Agent working directories, traditional apps), provided by the frame service nfs-server.

> **Planned:** A cross-node distributed file system and a distributed RDB are not implemented yet. Today, DFS is the `data/` directory on the node where nfs-server runs, and all RDB instances are local SQLite files.

See [Kernel: RDB, DFS and NamedStore](kernel-storage.md).

### kRPC, kevent and kmsg

- kRPC: the RPC protocol between system services. A request is JSON sent by HTTP POST, carrying the method name, parameters, a sequence number and a session token; services are usually mounted under `/kapi/<service_name>`. Implemented in `src/kRPC/` in the buckyos-base repository.
- kevent: event notification. node-daemon on each node provides the kevent service, on which services and apps publish and subscribe to events.
- kmsg: a reliable message queue, running as a separate service.

See [Kernel flow: kRPC end to end](flow-krpc.md) and [Kernel flow: kevent and kmsg](flow-kevent-kmsg.md).

### Other modules in `src/kernel/`

| Module | What it is |
| --- | --- |
| `buckyos-api` | The runtime, shared types and service clients used by all layers |
| `task_manager`, `workflow` | Persistent task management and the workflow service. They are basic services that other services depend on, and they run the same way as frame services |
| `node_updater` | A tool to check, migrate, back up and restore the local machine's data |
| `node_active` | The activation page |
| `node_executor`, `buckyos_agent_daemon` | Execute Agent commands on a node, or on a separate device |
| `computer_driver` | Desktop control driver (macOS, Windows), shared by the two executors in the previous row |
| `config_feed` | Library for signed configuration subscriptions |
| `sqlite_schema` | Initialization and format version marking of SQLite databases |

The source also contains two groups of modules, `klog` and `klog_daemon` (Raft-based log replication) and `slog` and `slog_daemon` (log collection), but they are not in the build manifest `src/bucky_project.yaml` and are not shipped with the system.

## Frame services

Frame services are general capabilities above the kernel that many apps and users share: AICC, the single entry point for AI calls; msg-center, the message center; nfs-server, the file and bucket service; repo-service, the app repository; aiworkspace, the AiWorkspace backend; control-panel, the control panel backend; and others. A Zone can start without them, but apps need them to be useful. The source code is in `src/frame/`.

At run time, frame services and kernel services are scheduled through the same path: when the Zone starts for the first time, the scheduler registers their `services/<service>/spec` and puts their instances in the `kernel` section of the node config, and node-daemon starts the processes on the host; the permission policy generated by the scheduler also puts them in the `kernel` group, like kernel services. The difference between the two is their role: the Zone's startup, login and scheduling do not depend on frame services. For the boundaries of frame services, how they are started, their identities and calling conventions, see [Frame services](frame-services.md); for which services exist, see [Default system services](system-services.md).

## App layer

The app layer is what users install. It is delivered as PIKG packages (`.pikg` files), except for local models (`model`), whose metadata is published through configuration subscriptions. Each package type lands in a different place:

- Types that produce app instances: static web apps `web`, apps with a backend `dapp`, and local models `model`. They are put in place by control-panel's installer, the scheduler and node-daemon together; `web` and `dapp` have one instance per user, and `model` has one instance per Zone.
- Types installed into a service or a node: Agent templates `agent`, skill packages `agent_skills`, AiWorkspace controls and templates `aiws`, and extension tools `ext_tools`.

An Agent is a special kind of app: when an Agent is created, the system uses a template to build a separate app for it, which OpenDAN runs. For who installs each kind of app, where it runs, and how identities and data are isolated, see [App layer: app categories](app-layer.md); for which kind a developer should choose, see [App types: which one to build](../sdk/app-types.md).

The AI OS is not a separate layer: AICC, aiworkspace and local-models are frame services; OpenDAN's code is in `src/frame/opendan/`, and at run time it runs as an app, with one process per Agent; Agents, Agent templates and skills belong to the app layer. See [AI OS overview](aios-overview.md).

## Design principles

BuckyOS is for ordinary people with no operations skills, and the following principles all serve that premise. Each one lists how it shows up in the code structure.

### Zero operations

The system must stay reliable, secure and upgradable without professional operations staff. How it shows: activation is done in a web page (`src/kernel/node_active/`); node configs, service addresses, permission policies and gateway configuration are all derived by the scheduler, with no configuration files written by people; installing, upgrading and uninstalling apps all go through the same "plan, confirm, schedule, converge" path, with no need to log in to a machine.

### What can be done above the kernel stays out of it

`src/readme.md` puts it this way: "keep the kernel simple; what can be done in an upper layer should not be done in a lower layer". The design principles add the next sentence: what does not have to be implemented in a system service should not be implemented in a system service. How it shows:

- The kernel contains only what Zone startup requires. AI calls, messaging, files and workspaces are all in `src/frame/`, not in the kernel.
- Following this idea, the default permission policy puts system services in three tiers: `kernel` (node-daemon, the scheduler, system-config, verify-hub, cyfs-gateway and the command-line tools), `system`, and `frame`, which has the fewest permissions. However, the policy generated by the scheduler currently puts every system service registered under `services/` in the `kernel` group, so the rules of the `system` and `frame` tiers do not yet restrict running services (see [Permissions and privacy](permission-and-privacy.md)).
- A feature that an app can build by combining the SDK and existing services does not get a new system service.

### Centralized state, deterministic derivation

Components do not cooperate by sending each other commands; they read and write state in system-config. The scheduler derives results from the state alone; node-daemon only recognizes one target state, `nodes/<node>/config`, and does not ask "what should I do". How it shows: the main loop in `src/kernel/scheduler/src/system_config_agent.rs` is "read all inputs, derive, write back in one transaction"; `node_main` in `src/kernel/node_daemon/src/node_daemon.rs` reads the node's configuration each round and converges the instances to the target state one by one.

The reason: the global state of a distributed system is hard to obtain completely and in real time, and commands issued on the basis of it are hard to execute completely and in real time, all the more so when the system is busy. So the scheduler does not do real-time "control and feedback" scheduling; instead, each node uses single-node logic that can converge, and catches up with the target state on its own. The cost is that immediate coordination across components has to go through the state and the scheduling loop, and designs must deliberately avoid hard-wiring real-time behavior.

### Let it crash

When something unexpected happens, log it and exit; by default, do not retry and do not try to start your own dependencies. Only node-daemon starts processes: each round it checks which services and apps should be running on the node and restarts any process that is not there. How it shows: `src/kernel/kmsg/src/main.rs` returns an error and exits as soon as login fails at startup, and waits for node-daemon to start it again in the next round; apart from starting cyfs-gateway and system-config first during boot, node-daemon starts the node's services concurrently, with no startup order.

### Zero trust and zero dependency

Zero trust: no call is trusted by default, not even inside the Zone. System services require requests to carry a session token, verify it themselves, and check permissions on both sides, "which user" and "which app"; a request is allowed only if both sides are. When the NodeGateway forwards a request to another node, it goes through rtcp, so nothing is sent in plain text even on the LAN. The current exceptions are that kevent's HTTP entry point does not require a token and that kmsg does not check the caller; see [Kernel flow: kevent and kmsg](flow-kevent-kmsg.md). How it shows: `get_kernel_service_url` in `src/kernel/buckyos-api/src/runtime.rs` connects directly only when there is a local instance, and otherwise always forwards through the NodeGateway; `enforce` in `src/rbac/` of the buckyos-base repository checks the app identity first, then the user identity.

Zero dependency: the core paths of a Zone do not depend on services outside the Zone. How it shows: system-config and verify-hub are both inside the Zone; the app packages that come with the system are shipped in `$BUCKYOS_ROOT/data/cache/` and installed by the Zone's own installer; the SN is optional.

### Logs first

Logs are infrastructure of a distributed system, not just a tool for development and debugging. Each service writes its logs to its own directory under `$BUCKYOS_ROOT/logs/`, rotated by size, with a default level of info (adjustable through `logs/log_settings.cfg` or the environment variable `BUCKY_LOG`). The development convention is to write one info-level log line when a request completes or a state is updated, so that after an error, what happened can be reconstructed from the logs. The `buckyos log` command (provided by control-panel) can list the services that have logs (`services`), and query (`query`), follow (`tail`) and export (`export`) redacted system logs.

## Implementation

- `src/readme.md`: the division of source directories and the direction of dependencies
- `src/bucky_project.yaml`: build modules and install locations
- `src/kernel/`: kernel services and libraries
- `src/kernel/buckyos-api/`: the runtime, types and service clients used by all layers
- `src/kernel/buckyos-api/src/rbac_config.rs`: the default permission policy and groups such as `kernel`, `system` and `frame`
- `src/kernel/buckyos-api/src/runtime.rs`: service discovery, `get_kernel_service_url`
- `src/kernel/buckyos-api/src/rdb_mgr.rs`: RDB instances
- `src/kernel/node_daemon/`: node-daemon; `node_main` in `src/node_daemon.rs` is the convergence loop
- `src/kernel/node_daemon/src/active_server.rs`: the activation service
- `src/kernel/node_daemon/src/kevent_server.rs`: the kevent service on the node
- `src/kernel/node_active/`: the activation page
- `src/kernel/sys_config_service/`: system-config
- `src/kernel/scheduler/`: the scheduler; `src/system_config_agent.rs` is the scheduling loop, and `src/system_config_builder.rs` is the initial configuration written at boot
- `src/kernel/verify_hub/`: verify-hub
- `src/kernel/kevent/`, `src/kernel/kmsg/`: event notification and the message queue
- `src/kernel/task_manager/`, `src/kernel/workflow/`: task management and workflow services
- `src/kernel/node_executor/`, `src/kernel/buckyos_agent_daemon/`: executors of Agent commands
- `src/kernel/node_updater/`: data checks, migration, backup and restore
- `src/kernel/config_feed/`: configuration subscriptions
- `src/kernel/computer_driver/`, `src/kernel/sqlite_schema/`: desktop control driver, SQLite format marking
- `src/kernel/klog/`, `src/kernel/klog_daemon/`, `src/kernel/slog/`, `src/kernel/slog_daemon/`: log replication and collection modules that are not shipped with the system
- `src/kernel/kmsg/src/main.rs`: exits when login fails at startup (an example of "let it crash")
- `src/frame/control_panel/src/sys_log_mgr.rs`: the log query and export behind `buckyos log`
- `src/frame/control_panel/src/pre_install_reconciler.rs`: preinstalled apps
- `src/frame/`: frame services
- `src/apps/`: built-in app packages
- cyfs-gateway repository: `src/apps/cyfs_gateway/` (the gateway program), `src/components/cyfs-gateway-lib/src/rtcp/` (rtcp), `src/components/cyfs-sn/` (SN)
- BNS repository: `src/apps/bns/`, `src/components/bns-*/`
- buckyos-base repository: `src/name-lib/`, `src/name-client/` (DID and name resolution), `src/kRPC/` (kRPC), `src/rbac/` (permission checks), `src/buckyos-kit/src/log_util.rs` (log directory, rotation and default level)
- cyfs-ndn repository: `src/ndn-lib/`, `src/named_store/`, `src/cyfs/` (CYFS and NamedStore)

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [Overview and design differences](../design/arch/01_overview.md)
- [BuckyOS architecture design principles](<../design/arch/BuckyOS 架构设计原则.md>)
- [System architecture diagram (drawio)](<../design/arch/BuckyOS Architecture.drawio>)
- [Network and access](../design/arch/06_network_and_gateways.md)
- [Direction for the on-disk data architecture](<../design/arch/buckyos 数据落盘架构方向.md>)
