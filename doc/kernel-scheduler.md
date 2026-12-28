<!-- source: doc/zh_CN/kernel-scheduler.md blob: f076e7568e15815ffc6a1276ddc98b0294c812ad -->
# Kernel: scheduler

The scheduler is the only component in the BuckyOS kernel that makes decisions: it reads the Zone's current state from system-config, derives what each node should run, where services can be reached and who has which permissions, and writes the results back to system-config. This article covers which objects the scheduler schedules, what its inputs are, which rules it computes by, and where its outputs are written; it is for developers who want to understand or change the scheduling logic. For what triggers a scheduling round, how the results are carried out on nodes, and how failures are retried, see [Kernel flow: what drives the scheduler](flow-scheduler-loop.md). The last section introduces the planned Thunk scheduling and how far it has been implemented.

Before reading, it helps to know [system-config](kernel-system-config.md): the scheduler's inputs and outputs are all keys in it.

## Role: a deterministic state deriver

In BuckyOS, only the scheduler makes decisions. Other components, including node-daemon on each node and the various services, only carry out, converge to and report on target states that have already been written.

The scheduler makes each decision atomic:

1. It reads all inputs at once;
2. It computes in memory, without reading any new state during the computation;
3. It combines all the decisions of the round into one transaction and writes it back.

Apart from the current time (used to judge whether instances are still alive), a decision depends only on the round's inputs and the previous round's snapshot, so it can be seen as a pure function. This design has a few direct benefits:

- Easy to reproduce. When something goes wrong, the round's inputs and time are enough to replay it offline, and tests only need to build in-memory data structures, without simulating the network and storage.
- Crash-safe. If the scheduler crashes before writing, the round's decisions have not taken effect, and the next round recomputes from scratch; if it crashes after writing, the decisions have taken effect in full. The services actually running are managed by node-daemon, so a scheduler crash only pauses new decisions and does not affect what is running.
- No storage of its own. All of the scheduler's state (including the snapshot) is in system-config, so no separate recovery procedure is needed.
- With only one decision maker, there is no need for a consensus protocol between decision makers. Consistency on the execution side is ensured by "idempotent convergence plus recomputation in the next round".

What the scheduler is not responsible for matters just as much: distributing and queuing tasks, orchestrating workflows and business semantics are not handled here. The scheduler only answers "what state should things be in" and "where should they go".

The scheduler's source code is in `src/kernel/scheduler/`. The core algorithm, `NodeScheduler`, is in `scheduler.rs` and does no IO; the parts that read and write system-config and translate actions into key-value operations are in `system_config_agent.rs`, `app.rs` and `service.rs`. The process runs in one of two ways:

- `scheduler --boot`: runs once when the Zone starts for the first time, writing the initial data and completing the first scheduling round;
- Resident mode: one round every 5 seconds, and at the same time a kRPC service `/kapi/scheduler` on port 3400. Its methods cover submitting, querying, canceling and retrying install plans (`submit_install_plan`, `get_install_plan_status`, `cancel_install_plan`, `retry_install_plan`), recomputing permissions (`refresh_rbac`), changing the gateway's shortcuts (`mutate_shortcut`), and `run_thunk`.

## Inputs

At the start of each round, the scheduler calls system-config's `dump_configs_for_scheduler` to get, in one call, all keys under six prefixes: `boot/`, `devices/`, `users/`, `services/`, `system/` and `nodes/`. Then it does two things.

First, it validates the app-related data: `system/app_registry` must exist and be well-formed; each app's spec must match the sequence number and host name assigned in the registry; the key of each app entry in a node config must equal its AppInstanceId. If anything is wrong, the round is abandoned outright: better to change nothing than to decide on the basis of wrong data.

Then it builds the scheduling data from these keys:

| Scheduling data | Source |
| --- | --- |
| Nodes | `devices/<node>/info`: node type, network region, container support, CPU, memory, GPU. When resource data is missing, 2000 MHz and 2 GiB of memory are assumed |
| Users | Accounts with the state Active in `users/<user>/settings` |
| Service specs | `services/<service>/spec` (system services) and `users/<user>/apps/<app>/spec` (apps). Static web apps have no process and take no part in placement |
| App instances | The `apps` entries in `nodes/<node>/config` are authoritative; instance reports only update their liveness time, and cannot create a placement out of nothing |
| System service instances | The `kernel` entries in `nodes/<node>/config` are authoritative, whatever the node's state; the instance reports `services/<service>/instances/<node>` only bring liveness time, state and ports to the entry on the same node, and a report with no entry (the service has been removed from that node) does not count |
| Previous snapshot | `system/scheduler/snapshot` |

## Scheduled objects

### Nodes (NodeItem)

Nodes carry resources. The node types are OOD, Server, Desktop, Mobile, Sensor and IoTController; only OOD and Server get service instances placed on them. Each node carries its own label `node:<node_id>`, which a spec can use to pin instances to a particular node.

The node states are New, Prepare, Ready, Abnormal, Unavailable, Removing and Deleted. Only Ready nodes can receive new instances. The node state is read from the `state` field of `devices/<node>/info` and treated as Ready when absent; the device information that node-daemon currently reports does not include this field, so node state does not actually take part in scheduling yet, and all nodes are treated as Ready.

A node's resources come from its device information: available memory is total memory minus the reported usage; available CPU is currently counted as the total, without subtracting actual usage.

### Service specs (ServiceSpec)

Specs are what gets scheduled; a spec describes a service's target state and resource needs. A spec's ID is the system service name, or an app instance's AppInstanceId (`<app_id>@<user_id>`). The main fields:

- `spec_type`: Kernel (system services), Service, App (apps). Currently every `services/<service>/spec` is treated as Kernel, and the Service type is unused.
- `best_instance_count`: the desired number of instances.
- `need_container`: whether it must run in a container. Apps need containers by default; apps with a script package, Agents that run on the owner's native runtime, and model apps do not.
- Resource needs: CPU, memory, GPU memory and compute. Currently every spec is counted as 50 MHz of CPU and 32 MiB of memory, with a GPU need of 0.
- `node_affinity`: a label the node must carry; currently only Agents that run on the owner's native runtime use it, to pin themselves to the designated node. `network_affinity`: the preferred network region; currently no spec sets it.
- `service_ports_config`: the mapping from service names to ports.

Spec states map to the `state` written in system-config as follows:

| Spec state | `state` in the configuration | How the scheduler handles it |
| --- | --- | --- |
| New | `new` | Places instances, then changes the state to Deployed |
| Deployed | `running` | Places more instances when there are too few |
| Disable | `stopped`, `stopping` | Apps: suspends the instances; system services: there is no disable operation, nothing is done |
| Deleted | `deleted` | Reclaims all instances |
| Abnormal | `restarting`, `updating` | Neither places nor reclaims |

The code also has a DeployFailed state, which nothing currently sets.

### Instances (ReplicaInstance)

An instance is one copy of a spec on a node, uniquely identified by (service identity, node). Its states are Prepare, Running, Suspended and Deleted. An instance carries a `last_update_time`, the most recent acceptable proof of liveness, which may come from a real report or from a temporary value that the scheduler injects at placement (see below).

### Service info (ServiceInfo)

Service info is the access information computed from live instances: a single instance when there is only one live instance, and otherwise a weighted set of instances (all weights are currently 100). When it is written to `services/<id>/info`, it contains each node's DID, network ID and port, with the selection method `random`. Both callers and gateways rely on it to find the service.

### OPTask

OPTask is the data structure for operations tasks, attached to nodes; only one task body, `NodeInitBaseService`, is defined. The logic that checks OPTasks is empty and produces no actions. OPTask is to be replaced by Function Instance; see the last section.

## One round of computation: `schedule()`

`NodeScheduler::schedule()` has four steps.

### Step 1: node review

New nodes are changed to Prepare, and Removing nodes to Deleted. Small systems with no more than 7 nodes get a simplification: if this step produced any actions, the rest of the round is skipped, so that node changes and instance changes do not pile up in the same round. As the previous section said, all nodes are currently Ready, so this step usually produces no actions.

### Step 2: instantiating and de-instantiating specs

This step runs only when the specs have changed: compared with the previous snapshot, the number of specs has changed, or a spec's state, instance count, CPU and memory needs, affinity or container requirement have changed. It also runs when an app is in the suspended state and has too few running instances. A model app's start/stop and resource needs change with every load; they are handled separately in each round under "Model apps" below, and here only its deletion counts as a change. Neither specs nor the system service entries in node configs carry versions, so upgrades of system services do not go through this step.

For each spec:

- New or Deployed: for apps, suspended instances are resumed first (sorted by node ID, until the desired count is reached), so that a restarted app returns to its original node and keeps using its original data volume. Then, if there are fewer instances than desired, the missing ones are placed. A New spec is changed to Deployed after placement, and written back to the configuration as `running`.
- Disable: for apps, all instances not yet suspended are marked Suspended, and the target state in the node config is changed to stopped. Disable for system services is currently not handled.
- Deleted: all instances of the spec are reclaimed. An app's node config entry is kept, with its target state changed to stopped, and on uninstall a cleanup request is attached; a system service's entry is deleted from the node config.

Scheduling only scales up, never down: when the number of existing instances is not below the desired number, nothing is done. A system service already written into a node config but not yet reported also counts as an existing instance, so if the specs change before its first report, no second copy is placed on another node; nor is it moved when its node is no longer Ready (the service's data is on that node). To move it, an administrator deletes that entry; it is then placed again in the first round in which the specs change. For how instances are handled when a node loses contact, see "Failures and retries" in [Kernel flow: what drives the scheduler](flow-scheduler-loop.md).

### Placement algorithm

Placement has two steps: filtering and scoring.

Filtering: a node must satisfy all of the following:

1. Its state is Ready;
2. Its type is OOD or Server;
3. If the spec needs a container, the node supports containers;
4. Its available CPU, memory, GPU memory and compute are not below the needs;
5. If the spec has a `node_affinity`, the node carries that label.

Scoring, where a higher score takes priority:

- Resource headroom: the average of the remaining CPU ratio and the remaining memory ratio after placement, multiplied by 100;
- Load balancing: the available CPU ratio multiplied by 50, which favors spreading instances out. Because available CPU is counted as the total, this term currently only reflects the instances already assigned to this node in the same round;
- Network affinity: plus 30 when the node's network region equals the spec's `network_affinity`.

Nodes with equal scores have no fixed order.

The required number of nodes is chosen from the highest score down. When several specs are placed in the same round, the scheduler keeps a "shadow ledger": each time an instance is placed, that node's available resources are reduced, so that the same round does not pile several specs onto one node and oversell it.

If a spec cannot find any eligible node, `schedule()` returns an error and the whole round is abandoned.

Ports are allocated by these rules:

- An app's `www` service: `10000 + app_index × 16`, where `app_index` is the sequence number that the registry assigned to the app; if this comes out as 10080, 10081 is used instead;
- Other services: the port given in the spec.

For app instances, the port allocated in the node config is authoritative; for system services, the port in the instance report is authoritative, that is, the port the service actually listens on after it starts.

A newly placed instance is immediately given the current time as its liveness time, so service info can be generated in the same round. This breaks the dependency cycle among kernel services during startup: service A needs to find service B when it starts, but B's service info only exists after B has reported. This temporary value is valid only in the round of placement; from the next round on, an instance counts as alive only through real reports.

### Model apps

Model apps (large models run locally) do not go through the general placement above; they are handled separately in each round. Based on the memory pool capacity in the model runtime that each node reports (the state and settings under `nodes/<node>/model_runtime/`), models are bound to nodes in order of spec ID. The only candidate node is the one where the system service `local-models` runs (it forwards requests only to the local machine, and the weights are only on that node), provided the administrator has not turned off local models on that node and its device is Ready; a model that does not fit is not bound. A Zone has only one `local-models`; earlier schedulers may have placed two, in which case the one with the smallest node ID is used and a warning is logged every round. Model instances on other nodes are stopped if running, and bound again to the candidate node if suspended; suspended instances whose assignment no longer holds are assigned again. On the same node, models waiting to start are started in the order of their requests; if the memory pool cannot fit a model, it waits, without preempting models already running; a running model is accounted at the larger of its reservation at assignment and its current resource needs. If a model app cannot be written in a round, only that app is skipped; the round's other actions are not affected.

### Step 3: resource optimization

Not implemented yet.

### Step 4: computing service info

For each spec, the instances whose state is Running and that have a proof of liveness within the last 90 seconds are collected, and new service info is generated from them. It is written back if it differs from the previous round, with at least 30 seconds between two writes for the same spec (except for the first write), so that service info does not change often when instance reports jitter. The comparison includes each instance's latest report time, so for a running service, service info is rewritten about every 30 seconds, usually with unchanged content.

The 90-second liveness window is not a request-level availability guarantee. The scheduler only cares about the moment an instance is "first judged to be offline", and tolerates a gap between the actual loss of contact and the instance being declared offline. So the rule for callers is: when service info says the service is available but access fails, retry; when service info says it is unavailable, return failure directly.

## Outputs

### Actions and their keys

`schedule()` returns a set of actions, which `system_config_agent.rs` then translates into key-value operations:

| Action | Writes |
| --- | --- |
| `ChangeNodeStatus` | `state` in `nodes/<node>/config` |
| `ChangeServiceStatus` | `state` in `services/<service>/spec` or `users/<user>/apps/<app>/spec` |
| `InstanceReplica` | The `kernel/<service>` or `apps/<app_instance_id>` entry in `nodes/<node>/config` |
| `UpdateInstance` | Apps: the entry's `target_state` is changed to stopped; system services: not implemented |
| `RemoveInstance` | Apps: the entry is kept, its target state changed to stopped and a cleanup request attached; system services: the `kernel/<service>` entry is deleted |
| `DropInstance` | Deletes an app entry (used when a model app moves to another node) |
| `UpdateServiceInfo` | `services/<id>/info` |

### Other outputs in the same transaction

Besides the actions above, the same round also produces the following, which go into the same transaction as the actions:

- In-place refresh of app entries: when the deployment descriptor of an app spec (the object ID of the AppDoc and `spec_generation`) changes, the execution spec and deployment descriptor of the corresponding entry in the node config are rewritten; app upgrades go through this path (for how the node replaces the app, see [Kernel flow: what drives the scheduler](flow-scheduler-loop.md)). An Agent's run mode (container or native) also follows changes to the owner's settings here.
- Permission policy: in the first round, or when users, nodes or specs (not counting model apps' start/stop and resource needs) have changed relative to the snapshot, `system/rbac/policy` is regenerated (see [Permissions and privacy](permission-and-privacy.md)). The node comparison includes the reported memory usage, so the policy is regenerated after every device information report (about every 30 seconds).
- Gateway configuration: `nodes/<node>/gateway_info` and `nodes/<node>/gateway_config` are generated for the affected nodes. When node information changes (again including memory usage), all nodes are regenerated; nodes where instances were placed or reclaimed, nodes whose app entries were refreshed in place, nodes that a model app moved away from, and nodes whose domain hosting configuration has expired are also regenerated. Kernel services are routed by the path `/kapi/<service>`, and apps by subdomain (see [Kernel: cyfs-gateway](kernel-gateway.md)).
- The content handler registry `system/content_registry`: regenerated from the content handlers declared by enabled apps.
- Node executor authorization: an authorization snapshot written into the node config, generated from `nodes/<node>/settings` and the Agent specs.
- Extension tools: `system/ext_tools/desired/<id>` is expanded according to each node's platform and written into `ext_tools` of the node config.
- The managed provider of AICC (the Zone's single entry point for AI calls): when the Zone uses an SN, the AI provider supplied by the SN in `services/aicc/settings` is kept consistent with the Zone configuration.

In bootstrap mode (`--boot`), the content registry, executor authorization and extension tools are not generated, and the expiry of the domain hosting configuration is not checked; the permission policy is always generated.

### Snapshot

After the transaction commits successfully, if the round's state (users, nodes, specs, instances, service info and its refresh times) differs from the previous snapshot, the scheduler writes it to `system/scheduler/snapshot`. The state includes instance report times, so a running Zone writes the snapshot in almost every round. The snapshot is used only for change detection in the next round; it is not a source of facts. The snapshot and the transaction are written separately: if a crash happens between them, the next round wrongly detects "a change" and rewrites the permissions and gateway configuration once more; because writes are idempotent, the result is unaffected.

## Thunk scheduling (planned, partly implemented)

> **Planned (partly implemented):** Replace OPTask with Function Instance as the scheduler's new primitive.
>
> Goal: the scheduling primitive is reduced from the imperative "execute some script on some node" to a pure function call `exec(fun_id, params)`. Such a call is called a Thunk, that is, a function plus parameters; the scheduler only decides on which node it is evaluated and does not understand business semantics. Mutable state with side effects is turned into immutable input through versioned node state `node_state(id, version)`; computation results are stored as named objects (immutable objects identified by content hash), so identical Thunks can reuse results across tasks. Workflow orchestration stays in the workflow service (user space), persistent task handoff and queuing are the job of task-manager, and the scheduler keeps its role of "only doing deterministic assignment".
>
> Implemented so far:
>
> - Data structures: `FunctionObject` (function type, content reference, whether the function is pure, types and schemas of parameters and results) and `ThunkObject` (`fun_id` plus parameters), both named objects, defined in `src/kernel/buckyos-api/src/thunk_object.rs`. The function types are ExecPkg, Script, OPTask, Operator and Native.
> - The scheduler's kRPC method `run_thunk` implements the node-selection half: it checks whether the parameters are ready (the existence check for object-ID parameters is currently placeholder logic: any non-empty value counts as existing), builds Ready nodes as candidates from the same system-config data, filters and scores them by resources, affinity and GPU need, and selects one node. The delivery half is a stub that only returns a receipt stating that an external dispatcher should bind the task to the node. Nothing in the repository currently calls `run_thunk`.
> - The workflow service executes Native Thunks in its own process (`LocalThunkRunner`), plugged in through the `ThunkDispatcher` interface, without going through the scheduler.
>
> Not implemented yet: cross-node delivery and node-side Thunk execution, the execution loop of OPTask, versioned node state, result reuse based on named objects, and a task distribution module responsible for persistent handoff. The Node Executor already present on nodes is currently used to execute Agent commands, not Thunks.

## Implementation

- `src/kernel/scheduler/src/scheduler.rs`: `NodeScheduler`, the scheduled objects, the four-step computation, the placement algorithm, service info computation, the OPTask structure
- `src/kernel/scheduler/src/system_config_agent.rs`: reading and validating inputs, building scheduling data, translating actions into key-value operations, in-place refresh of app entries, generating permissions and gateway configuration, the content registry, the scheduling loop
- `src/kernel/scheduler/src/app.rs`: how app instances are written into node configs, run modes, model app entries
- `src/kernel/scheduler/src/service.rs`: how system service instances and service info are written
- `src/kernel/scheduler/src/main.rs`: the `--boot` and resident modes, generation of the initial data
- `src/kernel/scheduler/src/system_config_builder.rs`: the initial keys and system service specs written at first startup
- `src/kernel/scheduler/src/zone_route_builder.rs`: generation of gateway routes
- `src/kernel/scheduler/src/executor_auth.rs`: the node executor authorization snapshot
- `src/kernel/scheduler/src/ext_tools_projection.rs`: expanding extension tools into node configs
- `src/kernel/scheduler/src/install_plan_executor.rs`: execution of install plans
- `src/kernel/scheduler/src/scheduler_server.rs`: method dispatch for `/kapi/scheduler`
- `src/kernel/scheduler/src/thunk_runner.rs`: the node-selection logic and delivery stub of `run_thunk`
- `src/kernel/scheduler/src/scheduler_test.rs`, `src/kernel/scheduler/src/model_pass_test.rs`: tests of the scheduling algorithm
- `src/kernel/buckyos-api/src/lib.rs`: the starting point of app ports, `BASE_APP_PORT`
- `src/kernel/buckyos-api/src/app_schema.rs`: the app registry and its validation, `native_agent_node`
- `src/name-lib/src/device.rs` in the buckyos-base repository: device information `DeviceInfo`, the source of node resources
- `src/kernel/buckyos-api/src/app_mgr.rs`: structures and state enums for service specs, instance reports and service info
- `src/kernel/buckyos-api/src/control_panel.rs`: the node config `NodeConfig`
- `src/kernel/buckyos-api/src/local_models.rs`: model runtimes and model assignment
- `src/kernel/buckyos-api/src/thunk_object.rs`: `FunctionObject`, `ThunkObject`
- `src/kernel/buckyos-api/src/scheduler_client.rs`: the scheduler's kRPC client
- `src/kernel/workflow/src/dispatcher.rs`, `src/kernel/workflow/src/local_thunk_runner.rs`: workflow's Thunk delivery interface and local execution
- `src/kernel/node_daemon/src/node_executor_host.rs`: the Node Executor on the node

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [Scheduler implementation notes](../design/arch/scheduler/scheduler.md)
- [Thoughts on the design of the BuckyOS scheduler](../design/arch/scheduler/scheduler_final.md)
- [Implementing a distributed scheduler with Function Instance](../design/arch/scheduler/使用function_instance实现分布式调度器.md)
- [A distributed scheduling system based on Function Instance](../design/arch/scheduler/function_instance调度器论文.md)
- [Node Executor design](../design/arch/node_exector.md)
- [Workflow Service technical requirements](<../design/workflow/workflow service.md>)
