<!-- source: doc/zh_CN/flow-scheduler-loop.md blob: 9e77f80b122524cbc79ed917dd78f9f027d27ee2 -->
# Kernel flow: what drives the scheduler

In scheduling and node convergence, BuckyOS components do not give each other direct commands. The user's intent is written into system-config, the scheduler derives each node's configuration from it, node-daemon brings the node to the state that configuration describes, and the running services write back what actually happened, which becomes the input of the next scheduling round. This article follows one turn of this loop in chronological order: what triggers a scheduling round, how a round reads, computes and writes, how node-daemon carries out installation, startup, stopping and upgrades, how state is reported, and how failures are retried. The whole article is tied together by one example: a user installing an app.

This article assumes you know the basic concepts of [system-config](kernel-system-config.md) and the [scheduler](kernel-scheduler.md); the latter covers what the scheduler schedules and how it computes, while this article covers what drives it and how its results are carried out.

## A closed loop

```mermaid
flowchart LR
  CP[Control Panel and other management entry points] -->|writes the desired state, spec| SC[(system-config)]
  SC -->|exports all inputs each round| S[scheduler]
  S -->|writes back node configs, service info, permissions and gateway configuration in one transaction| SC
  SC -->|reads this node's config every 5 seconds| N[node-daemon]
  N -->|deploys, starts, stops| P[service and app processes]
  P -->|instance reports| SC
  N -->|device info, app instance reports| SC
```

Each arrow in the diagram is one read or write to system-config. The result of this design: when any step fails, the next re-read can tell from the data what the system should look like and what it looks like now, and carry on from there. The system does not depend on any single operation succeeding; it depends on continuous convergence. Converging means bringing the actual state step by step to the desired state.

## What triggers a scheduling round

system-config currently has no change subscription, so scheduling is not triggered by events such as "a key changed". Scheduling is triggered in the following cases.

1. The resident loop. After the scheduler starts in resident mode, a background task runs one round every 5 seconds: it first waits 5 seconds, then reads, computes and writes. The round runs whether or not anything has changed; whether there is anything to write is decided by comparing the round's inputs with the previous round's snapshot.
2. A round triggered by an install plan. After the installation executor has written the desired state, it immediately runs one extra round in the same process (which also starts by waiting 5 seconds), and marks the installation as complete only after this round has succeeded. When the Control Panel calls `retry_install_plan` to retry an installation, another round is run as well. When the scheduler restarts, it first finishes the install plans left incomplete last time (each plan also runs one round), and only then starts the kRPC service and the resident loop.
3. Bootstrap scheduling at first startup. When a Zone starts for the first time, node-daemon on the first OOD finds that there is no `boot/config` in the local system-config yet, and runs the scheduler once as `scheduler --boot`: it writes the initial data with `create` (an existing key makes it fail, which prevents overwriting), runs one scheduling round, has system-config refresh its trusted public keys, and exits. After that, node-daemon starts the resident scheduler according to the node config. For this part, see [Kernel flow: boot](flow-boot.md).
4. Recomputing permissions only. After the Control Panel changes user groups, Agent runtime settings and the like, it calls the scheduler's `refresh_rbac`. This only regenerates `system/rbac/policy` and does no placement.

So between being written and being seen, a change passes through several waits: the scheduler reads the new spec within 5 seconds; node-daemon reads the new node config within 5 seconds; only then does deployment start. Service info for a given service is refreshed at most once every 30 seconds, and clients also cache keys under `services/` for 10 seconds.

## What happens in a round

Every round has three steps, read, compute and write: it reads all inputs at once with `dump_configs_for_scheduler` and validates them; it computes all of the round's actions in memory, along with the accompanying permission policy, gateway configuration and so on; then it commits them together as one `exec_tx`, so that either all take effect or none does. After a successful commit, the snapshot is written separately. When the inputs have not changed, the round's transaction is empty. However, instance report times and node memory usage keep changing, so in a running Zone, service info, the permission policy and gateway configuration are rewritten about every 30 seconds, usually with unchanged content. For what each step computes, see [Kernel: scheduler](kernel-scheduler.md).

## How node-daemon converges

node-daemon on each node also has a loop that runs one round every 5 seconds. In each round:

1. Every 30 seconds, it collects local information and writes it to `devices/<node>/info`, also publishing a `/devices/<node>/info` event through kevent; when the Zone is configured with an SN (a public node that provides DDNS, certificate challenges and relay for the Zone), it also reports to the SN.
2. If the local machine is an OOD, it makes sure the local system-config is running.
3. It reads `nodes/<node>/config`.
4. For each kernel service and each app instance in the node config, it calls `ensure_run_item_state()` to bring it to the target state. Kernel services and apps are each handled at most 4 at a time; for model apps, stops are carried out before starts, because model apps share the memory pool.
5. For app instances that carry a cleanup request and whose target state is not running, it performs one cleanup.
6. It reads `nodes/<node>/gateway_info` and `nodes/<node>/gateway_config`; if their content has changed, it writes them to `$BUCKYOS_ROOT/etc/node_gateway_info.json` and `$BUCKYOS_ROOT/etc/node_gateway.json` and has the local cyfs-gateway reload them, restarting it if necessary.

`ensure_run_item_state()` is a small state machine. In the node config, the target state `Started` means "running", `Exited` means "deploy only", and any other value means "stopped". It first observes the instance's current state, then decides what to do:

| Target | Current state | Action |
| --- | --- | --- |
| Running | Started | Nothing |
| Running | Does not exist | Deploy, then start |
| Running | Stopped, exited | Start |
| Running | Deploying | Wait for the next round |
| Stopped | Started | Stop |
| Stopped | Anything else | Nothing |
| Deploy only | Does not exist | Deploy |

How deployment and startup are done depends on the type of instance:

- Kernel services: deployment installs the package specified in the node config from the system's package environment; the system service entries in the node config currently give only the package name, not a version, so the copy installed with the system under `bin/<service>/` is used. Startup runs the start script in the package and passes the service, through an environment variable, a login assertion signed by this device.
- Apps: the run mode is first determined from the app package and the node's capabilities, and each mode is handled separately. For a container app, the image is prepared and then the container is started; a script app can run in a container, or be run directly by the node's own Deno; an Agent runs in a container, or directly on the node's own runtime; a model app has its engine and weights prepared in the background, and is started in some round after they are ready.

Upgrades need no separate command. An app's spec carries a deployment descriptor: the object ID of the AppDoc and a `spec_generation` that is incremented on every installation and upgrade. Once the new version is written into the spec, the scheduler, in the next round, rewrites in place the deployment descriptor of the corresponding entry in the node config. When node-daemon observes an instance, it compares what is running with the deployment descriptor in the configuration: if the container's labels or the deployment identifier recorded by a native process do not match, the instance is treated as "stopped" or "does not exist", so it is redeployed and started according to the table above, and the new version replaces the old one.

System services do not take this path: neither their specs nor their node config entries carry versions; their programs are upgraded together with the whole system, without the scheduler's involvement.

## How state is reported

The scheduler learns about reality from three kinds of reports:

- Device information: node-daemon writes `devices/<node>/info` every 30 seconds, and the scheduler uses it to build nodes and resources.
- System service instances: the runtime (`buckyos-api`) in each service process periodically reports `services/<service>/instances/<node>`, at most once every 30 seconds per service; the report includes the state, the port actually listened on, the process ID and an expiry time (report time plus 90 seconds).
- App instances: each time node-daemon observes an app instance, it writes `services/<app_instance_id>/instances/<node>`, including the state, health and deployment descriptor; when deployment or startup fails, it reports "exited" and "unhealthy", with an error code and error message.

From these, the scheduler judges which instances are still alive and generates `services/<id>/info` (for the liveness window and refresh interval, see "Step 4: computing service info" in [Kernel: scheduler](kernel-scheduler.md)), which both callers and gateway configuration rely on (for how services are called, see [Kernel flow: kRPC end to end](flow-krpc.md)).

## Example: installing an app

Below we follow one complete installation, assuming a Zone with a single OOD and an app with a backend (`dapp`). A static web app (`web`) has no process: the scheduler places no instance for it and only generates gateway entries and permissions for it in the same round, its spec state stays `new`, and the node convergence steps that follow do not apply.

```mermaid
sequenceDiagram
  participant CP as Control Panel
  participant EX as Scheduler (installation executor)
  participant SC as system-config
  participant ND as node-daemon
  participant APP as App instance
  CP->>EX: submit_install_plan
  EX->>SC: Transaction with registry, spec (new), installation record
  EX->>SC: Extra scheduling round, reads all inputs
  EX->>SC: Transaction with node config entry, spec (running), service info, gateway, permissions
  EX->>SC: Installation record set to Installed
  EX-->>CP: Execution complete
  ND->>SC: Reads node config
  ND->>APP: Deploys, starts
  ND->>SC: Instance report (started)
  ND->>SC: Reads gateway configuration, reloads local gateway
  Note over EX,SC: Every round after that, live instances refresh service info
```

1. Preparing the install plan. The user installs the app in the Control Panel. The Control Panel's installation task resolves the app, checks it, fetches the package and verifies it, in that order, producing an install plan; in the preparation phase, it first writes the contents of the `.pikg` into the local NamedStore, then calls the scheduler's `submit_install_plan`. The later deployment and activation phases wait for the execution result: they query every 2 seconds, for up to 180 seconds.
2. Writing the desired state. The scheduler creates an execution record `system/scheduler/install_plan_executions/<id>` for the plan; submitting the same plan again only yields the same record. Then it reads `system/app_registry`, assigns the app a sequence number and host name, and, in one transaction conditioned on the registry's revision, writes together: the new registry; `users/<user>/apps/<app>/spec` (state `new` if the app starts automatically, otherwise `stopped`, with `spec_generation` incremented); the installation record `users/<user>/apps/<app>/install_record` (deploying); the default access policy, when the app is exposed publicly; and the execution record. When the registry is modified concurrently, it re-reads and retries, up to 8 times.
3. Scheduling a round immediately. The scheduler runs a scheduling round in the same process. The new spec's state is New, so it gets placed: filtering and scoring pick a node, an `apps/<app_instance_id>` entry is written into `nodes/<node>/config` (target state `Started`, `www` port `10000 + app_index × 16`, deployment descriptor, run mode), and the spec state is changed to `running`. The same transaction also contains that node's gateway info and gateway configuration, the new line `g, app:<app_id>, app` in the permission policy, the content handler registry (when the app declares content handlers), and this app's service info. The new instance was given a temporary liveness time at placement, so its service info is already generated at this point.
4. Marking the installation complete. After this round commits successfully, the scheduler, conditioned on the spec's revision, changes the installation record to Installed and the execution record to complete, then returns to the Control Panel. If the spec was changed in between (for example, local-models filled in the `model` section of a model app that was just installed) but it is still this deployment, the scheduler re-reads and retries; if it has already been replaced by another deployment, this execution ends with a failure that is not retried. Note: Installed means that the target state has been published to the node config; it does not mean that the app is up and running.
5. Node convergence. Within 5 seconds, node-daemon on the target node reads the new entry, observes that the instance does not exist, and deploys it (for example by preparing the container image), then starts it. During deployment, the instance state is reported in every round.
6. The gateway takes effect. In the same round, node-daemon finds that the gateway configuration has changed, writes the local files and reloads cyfs-gateway; the app's subdomain becomes accessible.
7. Reporting and service discovery. Once the instance has started, node-daemon reports "started". In every scheduling round after that, the instance counts as alive. The temporary liveness time given at placement is valid only for that round: if the app takes a long time to report that it is running, the service info drops this node at the next permitted refresh (at most once every 30 seconds per service), and adds it back once the app reports that it is running.

Stopping, restarting and uninstalling go through the same loop; only the desired state written is different:

- Stop: the Control Panel changes the spec state to `stopped`, the scheduler marks the instance as suspended and changes the target state in the node config to stopped, and node-daemon stops it.
- Restart: the state is changed back to `running`, and the scheduler prefers to resume the original suspended instance, so the app returns to its original node and uses its original data volume.
- Uninstall: the Control Panel first writes a cleanup request `users/<user>/apps/<app>/removal` (which records whether data is kept or deleted), then changes the spec state to `deleted`. The scheduler keeps the entry in the node config, changes its target state to stopped and attaches the cleanup request. After stopping the instance, node-daemon cleans up as requested, then writes the result (which paths, volumes, packages and images were deleted, and what was kept) to `services/<app_instance_id>/removal/<node>`.

## Failures and retries

Every segment of the loop handles failure by "trying again next time"; there is no dedicated compensation procedure.

On the scheduler side:

- Read failures (system-config unreachable, input validation fails): the round is abandoned and tried again 5 seconds later.
- Computation failures (for example a spec cannot find an available node, or a key fails to parse): the round is abandoned, nothing is written, and it is tried again 5 seconds later. A spec that cannot be placed makes the other changes in the same round wait too, until the problem goes away (see "Placement algorithm" in [Kernel: scheduler](kernel-scheduler.md)).
- Commit failures: the transaction is atomic, so none of the round's decisions take effect; 5 seconds later, the round is recomputed from the new inputs.
- Snapshot write failures: the background loop exits and logs an error. The scheduler process itself keeps running and kRPC methods such as installation remain available, but there is no more periodic scheduling until the scheduler restarts.
- The round triggered by an installation and the bootstrap scheduling only require "one successful round": if any of reading, computing or writing fails, the round is retried every 5 seconds until it succeeds. Meanwhile, `submit_install_plan` does not return. After the call times out on the Control Panel side, the Control Panel queries the execution record instead, and when it sees that the desired state has been written, it calls `retry_install_plan` to push another round; if the installation is still not complete after the full 180 seconds, it ends with a retryable deployment failure. At that point the desired state has already been written, and the background loop will still place and start the app, but the execution record and the installation record are marked complete only after the next retry, or the recovery at scheduler restart, completes a successful round.
- When the scheduler restarts, it continues the install plans left incomplete: those whose desired state has not been written are executed again, and those whose desired state has been written but whose scheduling has not completed get one more scheduling round.
- The rounds above (resident loop, installation-triggered, retries, `refresh_rbac`) share one lock within the same process, so only one round runs at a time: each round reads, computes and writes without a revision condition, so if they ran concurrently, a round that read earlier and committed later would overwrite newer results with old inputs (for example, setting a model app's target state back to started).

On the node-daemon side:

- The node config cannot be read: no adjustments are made in this round, instances already running stay as they are, and the config is read again in the next round. This is how instances on other nodes keep running when the OOD hosting system-config is down.
- Deployment or startup fails: it is logged and retried in the next round. An app's failure is also written into its instance report, with an error code and the reason; the scheduler currently makes no decisions based on these errors. When an app run natively on the host exits abnormally, node-daemon waits with a backoff starting at 5 seconds and growing up to 300 seconds before starting it again, and the error stays in the report in the meantime. Both belong to the deployment that failed: an updated or rolled-back version starts at once, and stopping or restarting the app also clears them.
- The instance exits by itself: the next round observes "exited", and since the target is still running, it is started again. This is self-healing local to the node.

When a node loses contact, the instances on it stop reporting; after 90 seconds they no longer count as alive, and the service info drops the node at the next refresh. Instances are not migrated to other nodes: as far as the scheduler is concerned, they are still placed on the original node, the instance count is not short, and nothing needs to be added. Although the spec states include DeployFailed (deployment failed) and Abnormal (abnormal), the scheduler currently does not set them on its own based on how things are running.

> **Planned:** Self-healing and migration of placed instances: when a node loses contact for a long time or deployment fails repeatedly, the scheduler marks the spec as deployment failed or abnormal, and reclaims the instances or rebuilds them on other nodes.

## Implementation

- `src/kernel/scheduler/src/main.rs`: the resident and `--boot` modes; in resident mode, starting the background scheduling loop and recovering incomplete installations
- `src/kernel/scheduler/src/system_config_agent.rs`: `schedule_loop`, `build_schedule_plan`, reading and validating inputs, `refresh_rbac`, in-place refresh of app entries, gateway and permission outputs
- `src/kernel/scheduler/src/scheduler.rs`: `schedule()`, placement, service info computation
- `src/kernel/scheduler/src/app.rs`: writing, stopping and uninstalling app instance entries
- `src/kernel/scheduler/src/install_plan_executor.rs`: executing install plans, triggering scheduling, marking completion and recovery
- `src/kernel/scheduler/src/scheduler_server.rs`: method dispatch for `/kapi/scheduler`
- `src/kernel/node_daemon/src/node_daemon.rs`: the node-daemon main loop, device information reports, handling node configs and gateway configuration, triggering bootstrap scheduling
- `src/kernel/node_daemon/src/run_item.rs`: the `ensure_run_item_state()` state machine
- `src/kernel/node_daemon/src/kernel_mgr.rs`: deploying, starting and stopping kernel services
- `src/kernel/node_daemon/src/app_mgr.rs`: controlling app instances, instance reports, uninstall cleanup
- `src/kernel/node_daemon/src/app_loader.rs`: deciding the app run mode, deploying, starting, observing and comparing deployment descriptors
- `src/kernel/node_daemon/src/native_app.rs`: app processes run natively on the host, and failure backoff
- `src/kernel/node_daemon/src/service_pkg.rs`: loading service packages and executing scripts
- `src/kernel/buckyos-api/src/runtime.rs`: instance reports from service processes (`update_service_instance_info`)
- `src/kernel/buckyos-api/src/control_panel.rs`: `NodeConfig`, writing instance reports
- `src/kernel/buckyos-api/src/app_mgr.rs`: structures for instance reports, instance states and more
- `src/kernel/buckyos-api/src/app_install.rs`, `src/kernel/buckyos-api/src/scheduler_client.rs`, `src/kernel/buckyos-api/src/app_lifecycle.rs`: installation records, install plan execution records, uninstall cleanup requests and reports
- `src/frame/control_panel/src/app_install_deployer.rs`: the Control Panel submitting install plans and waiting for the result
- `src/frame/control_panel/src/app_install_driver.rs`: the phases of the installation task; the preparation phase writes into NamedStore
- `src/frame/control_panel/src/app_installer.rs`: writing the spec and cleanup requests on stop, start and uninstall
- `src/frame/control_panel/src/user_mgr.rs`, `user_group_mgr.rs`, `agent_mgr.rs`, `agent_runtimes.rs`: calling `refresh_rbac`
- `src/kernel/node_daemon/src/model_runtime/`: carrying out model app stops before starts
- `src/kernel/buckyos-api/src/system_config.rs`: the client's 10-second cache for `services/`

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [Scheduler implementation notes](../design/arch/scheduler/scheduler.md)
- [Thoughts on the design of the BuckyOS scheduler](../design/arch/scheduler/scheduler_final.md)
- [Chapter 4: the life and death of a Service](<../design/sdk/introduce/Chapter4 Service lifecycle.md>)
