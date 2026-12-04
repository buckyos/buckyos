<!-- source: doc/zh_CN/frame-services.md blob: 6aa06584ae94ce67290b7949a489ebc1615de1ae -->
# Frame services

Frame services are system services above the kernel that many apps and users share, such as AICC, the single entry point for AI calls; msg-center, the message center; and nfs-server, the file and bucket service. This article covers the boundaries and conventions of this layer: which capabilities belong here, how frame services are installed, scheduled and run, their identities and permissions, and how they call each other and how they and apps call each other. It is for contributors who want to modify or add system services, and for developers who want to know how the services behind their apps work. For which services exist and what each one does, see [Default system services](system-services.md).

## What goes in this layer

A capability belongs in frame services only if it meets all of the following:

- It is not a prerequisite for Zone startup. Without it, the Zone can still start, log users in and schedule. What Zone startup requires (node-daemon, cyfs-gateway, system-config, the scheduler, verify-hub) belongs to the kernel.
- It is a shared capability. It serves many apps and many users and is deployed once per Zone, rather than installed as one instance per user like an app.
- Others can depend on it. Apps, Agents and other services can all call it. Ordinary apps do not depend on each other; that is exactly the difference between frame services and apps.
- It needs more permissions than an app, but fewer than the kernel. For example, msg-center manages the mailboxes of all users, and nfs-server manages the buckets of all apps.

Conversely, a feature that serves only one kind of business, or that can be built by combining the SDK and existing services, should be an app. The design principles put it this way: what does not have to be implemented in a system service should not be implemented in a system service. Adding a frame service means one more resident process, one more set of permission rules and one more interface to keep compatible for a long time, so the bar should be high.

## Source location and run-time form

The source code of frame services is in `src/frame/`. "Frame service" is a layer in the architecture; at run time, frame services go through the same scheduling path as kernel services, and the difference lies in their role (Zone startup does not depend on frame services):

- The scheduler registers both kernel services and frame services as `services/<service>/spec` and writes their instances into the `kernel` section of the node config, and node-daemon starts their processes on the host in the same way.
- For permissions, the default permission policy (`src/kernel/buckyos-api/src/rbac_config.rs`) defines three groups for system services: `kernel` (all permissions), `system` (all permissions except security-related data) and `frame` (the fewest permissions). Most frame services are listed in the `frame` group; control-panel (the system's control plane, which changes system configuration on behalf of users) and local-models are listed in the `system` group. But when the scheduler generates the permission policy, it puts every system service registered under `services/` in the `kernel` group, so the frame services running today actually have the same permissions as kernel services; see "Identity and permissions" below.
- `src/kernel/` also contains a few basic services (task-manager, kmsg, workflow) that run the same way as frame services.
- OpenDAN's source code is in `src/frame/opendan/`, but it is not a Zone-level service: it is the loader of Agents, runs as an app, and has one process per Agent. For how it runs, see [App layer: app categories](app-layer.md).

> **Planned:** The node config has a separate `frame_services` section, and the runtime types include `FrameService`, reserved for frame services that can be installed separately and run in containers. This is not enabled yet: `FrameServiceInstanceConfig::new` simply returns "not implemented", and node-daemon does not handle this section. Until then, frame services can only ship with the system.

## Installation, scheduling and running

From build to being called, a frame service goes through these steps:

1. Shipped with the system. A frame service is a build module in `src/bucky_project.yaml`, is installed to `$BUCKYOS_ROOT/bin/<service>/`, and is upgraded together with the system.
2. Registered at first startup. When the Zone starts for the first time, the scheduler, in bootstrap mode, writes the `services/<service>/spec` of each system service: the service's metadata (an AppDoc of type `service`), the desired number of instances (currently always 1), the main port, the exposed path `/kapi/<service>`, and the RDB instances, buckets and storage quota it needs. For services with adjustable settings, it also writes default `services/<service>/settings`.
3. Placed. The scheduler picks one of the OOD or Server nodes whose state is Ready, and writes the instance into `kernel.<service>` of `nodes/<node>/config`.
4. Started. Each round, node-daemon on that node checks which services should be running on the node. When a service is not running, it signs a login credential with the local device's private key, puts it in the environment variable `<SERVICE_NAME>_SESSION_TOKEN` (the service name in upper case, with `-` replaced by `_`, for example `AICC_SESSION_TOKEN` or `MSG_CENTER_SESSION_TOKEN`), then starts the program under `$BUCKYOS_ROOT/bin/<service>/`. If the process exits, it is started again in the next round.
5. Reported. Once the service process has logged in, it starts listening on its port and periodically writes its instance info (node, port, process ID, health) to `services/<service>/instances/<node>`. The scheduler aggregates the instance info of all nodes into `services/<service>/info`, which callers use to find the service.

Frame services run on the host as node-daemon's system user (root on Linux), without container isolation. The permission policy limits what they can access through system interfaces, not what the process can do on the host. This is also why frame services can currently only come from the system release and cannot be installed by third parties.

## Ports and the `/kapi/<service>` entry point

Each system service listens on a fixed main port. Frame services use the range 4000–4999 (for example `4040` for aicc and `4050` for msg-center); the port numbers are defined in the client files in `src/kernel/buckyos-api/`. For each service's port and entry point, see the table in [Default system services](system-services.md); for the complete port table, see [Paths and ports](../sdk/enterprise/paths-and-ports.md).

Callers should not hard-code ports and node addresses. Instead, they let the runtime (`BuckyOSRuntime` in `buckyos-api`) choose an address based on `services/<service>/info`:

- If the service has a running instance on the local node: connect directly to `http://127.0.0.1:<port>/kapi/<service>`, without going through the gateway.
- Otherwise: access the local NodeGateway at `http://127.0.0.1:3180/kapi/<service>`, and the gateway forwards the request through an rtcp tunnel to a node that has an instance. Even if the target is on the same LAN, the request goes through the encrypted tunnel.
- Apps and Agents running in containers replace `127.0.0.1` with the host address given by the environment variable `BUCKYOS_HOST_GATEWAY`.
- Pages in the browser and clients outside the Zone access `https://<zone-domain>/kapi/<service>`, routed by the ZoneGateway.

Routing is based on the service name after `/kapi/`, so service names must be unique within a Zone, and all methods under one service name are handled by that service.

## Identity and permissions

A frame service's identity is `system:<service_name>`, for example `system:aicc`. At startup, it exchanges the login credential from node-daemon with verify-hub for a session token, which the runtime then renews in the background. It presents this token when it calls other services.

The permissions that the default policy designs for the `frame` group are: read the global configuration and user information under `boot/*` and `system/*`; read and write its own data under `services/<service>/`, and only read the `info` of other services; manage its own buckets, and upload objects to and read objects from NamedStore. Any further permissions are written out one by one, for example aiworkspace may call AICC on behalf of the initiator (`obj://aicc/on_behalf_of`). The `system` group has all permissions except security-related data (`security/*`) and a few items denied one by one.

These groups do not currently constrain running services. The permission policy is assembled from the default policy and the `system/rbac/policy` generated by the scheduler, and the scheduler writes a line `g, system:<service>, kernel` for each system service that has a registered `services/<service>/spec`. The "allow everything" rule of the `kernel` group comes before the rules of `frame` and `system`, and takes effect because "the first matching rule decides the result". So today every frame service actually has the permissions of the `kernel` group, including reading and writing `security/*`. For how the policy is assembled and how rules are matched, see [Permissions and privacy](permission-and-privacy.md).

When handling a request, a frame service must check the caller: first verify the session token, then check with the permission policy. Every request carries identities on two sides, "which user" and "through which app (or service)", and is allowed only if both sides are. When a user calls msg-center through an app, both the user and the app must have the permission.

## Calling conventions

Frame services communicate with each other, and with apps, as follows:

- Requests and responses use kRPC: JSON requests by HTTP POST, sent to `/kapi/<service>`. Rust code uses the clients in `buckyos-api` (for example `aicc_client.rs` and `msg_center_client.rs`); TypeScript code uses the SDK provided by buckyos-websdk.
- Notifications of state changes use kevent, messages that need reliable delivery use kmsg, and long-running work is handed to task-manager and recorded as a task, whose result the caller queries or waits for. Note that kevent's HTTP entry point does not require a session token and kmsg does not check the caller's permissions, so do not rely on them to carry content that only specific callers should see.
- Services generally do not call apps. In the few cases where a service needs to call back into an app, such as the Hook of a self-host group, the app declares its own HTTP interface, the service signs the request with a key agreed by both sides (HMAC-SHA256), and the app verifies the signature, without needing the BuckyOS runtime.
- A service is not responsible for starting the services it depends on. When a dependency is unavailable, the call fails and the caller handles the error; node-daemon makes sure processes stay alive.

For the details of these mechanisms, see [Kernel flow: kRPC end to end](flow-krpc.md) and [Kernel flow: kevent and kmsg](flow-kevent-kmsg.md).

## Where data goes

- Settings: settings that users can adjust go in `services/<service>/settings` in system-config; the instance info that the service reports itself is in `services/<service>/instances/<node>`.
- Structured data: declare RDB instances in `services/<service>/spec`. The runtime in the service process (`rdb_mgr`) computes the location of the database file from the declared partition; the service does not decide where its database lives. The default `user_data` partition is at `$BUCKYOS_ROOT/data/<service>/`, where most services keep their main data.
- Object and file content: declare buckets and a storage quota in the spec; the content is stored in NamedStore and managed by nfs-server.
- Local directories: `buckyos-kit` defines three directories, `$BUCKYOS_ROOT/data/srv/<service>/` (the service's persistent data), `data/var/<service>/` (run-time data, such as login sessions) and `data/cache/<service>/` (caches that can be rebuilt); logs are under `$BUCKYOS_ROOT/logs/`.

For storage details, see [Kernel: RDB, DFS and NamedStore](kernel-storage.md); for which data needs to be backed up, see [Key data, backup and restore](../sdk/enterprise/backup-and-key-data.md).

## Implementation

- `src/frame/`: source code of the frame services
- `src/bucky_project.yaml`: build modules and the install location `bin/<service>/`
- `src/kernel/scheduler/src/system_config_builder.rs`: registers the `services/<service>/spec` of each system service at boot (`build_kernel_service_spec`)
- `src/kernel/scheduler/src/service.rs`: writes service instances into node configs and generates `services/<service>/info`
- `src/kernel/scheduler/src/scheduler.rs`: node filtering (`filter_node_for_instance`)
- `src/kernel/node_daemon/src/kernel_mgr.rs`: starts system services and generates login credentials
- `src/kernel/node_daemon/src/service_pkg.rs`: starting, stopping and checking the status of system service processes
- `src/kernel/node_daemon/src/node_daemon.rs`: the convergence loop of `node_main`, and the not-yet-enabled `frame_services`
- `src/kernel/buckyos-api/src/app_mgr.rs`: `KernelServiceSpec`, `FrameServiceInstanceConfig`, `ServiceInstanceReportInfo`, `ServiceInfo`
- `src/kernel/buckyos-api/src/control_panel.rs`: `NodeConfig`
- `src/kernel/buckyos-api/src/runtime.rs`: the runtime type `BuckyOSRuntimeType`, instance reporting, `get_kernel_service_url`
- `src/kernel/buckyos-api/src/lib.rs`: `get_service_session_token_env_key`
- `src/kernel/buckyos-api/src/rbac_config.rs`: the default permission policy and the `kernel`, `system` and `frame` groups
- `src/kernel/buckyos-api/src/*_client.rs`: the Rust clients of the system services, and the port constants in them
- `src/kernel/buckyos-api/src/group_hook.rs`: request signing for self-host group Hooks
- `src/kernel/buckyos-api/src/rdb_mgr.rs`: declaration of RDB instances and the location of database files
- `src/kernel/scheduler/src/system_config_agent.rs`: puts system services in the `kernel` group when generating the permission policy
- `src/buckyos-kit/src/path.rs` in the buckyos-base repository: conventions for service data directories

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [Overview and design differences](../design/arch/01_overview.md)
- [Service installation and upgrade](../design/arch/05_delivery_pkg_system.md)
- [API Runtime](../design/arch/08_api_runtime.md)
- [Identity and permissions](../design/arch/07_identity_and_rbac.md)
