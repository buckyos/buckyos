<!-- source: doc/zh_CN/kernel-system-config.md blob: f8ba1761d5bccc602210ed12fb1c2661877d359d -->
# Kernel: system-config

system-config is the KV service in the BuckyOS kernel that stores the Zone's state, and it is the "source of truth" for the whole Zone: users, devices, services, permissions and scheduling results are all written here. This article is for developers who want to understand the BuckyOS kernel, or who need to read and write configuration in system services. It explains why system-config is designed this way, how the key space is organized, which categories the data falls into, how the consistency and permissions of reads and writes are ensured, and how far high availability with multiple OODs has got.

In this article, a Zone is a logical cloud formed by a group of devices belonging to the same owner, and the basic scope that BuckyOS manages and schedules; an OOD (Owner Online Device) is a node in the Zone that hosts core services such as system-config and the scheduler.

## Why have a source of truth

Devices in a Zone come and go; services are installed, upgraded and stopped; users and permissions change too. If this state were scattered across each service's own storage, services would have to notify and synchronize each other, and when something went wrong it would be hard to answer "what should the system look like now".

BuckyOS writes the state of the control plane into one KV store, and all kernel components work around it:

- Management entry points (for example the Control Panel) write the user's intent as a "spec", that is, the desired state;
- The scheduler reads the whole state, derives what each node should run, where services can be reached and who has which permissions, and writes the results back;
- node-daemon on each node reads the configuration written for its node, brings the node to the target state, then reports back what actually happened;
- Each service reads its own settings and the addresses of other services from here.

Components do not send each other commands; they cooperate by writing and reading data. The benefits: the system's goals and its current state can both be inspected directly; a scheduler decision depends only on the one set of data it read, so with the same data it can be reproduced offline; and any component, after a restart, can pick up its work by reading again.

There are two costs. First, system-config must be available before most services; it is on the critical path of startup (see [Kernel flow: boot](flow-boot.md)). Second, it is not a general-purpose distributed configuration center like etcd or Consul: there is currently no change subscription, and no data replication across nodes. BuckyOS is aimed at Zones for individuals, families and small organizations, where data volumes and write rates are low, so polling plus transactions is enough.

## Service and storage

system-config is a separate process; its source code is in `src/kernel/sys_config_service/`. It runs on the OOD and is started and watched over by node-daemon.

- It serves requests over kRPC (the RPC protocol between system services), at the path `/kapi/system_config` on port 3200. The root path of the same port also hosts the Zone's DID resolution service, which answers queries for the DID Documents of devices, users and others in the Zone.
- Data is stored in the embedded database sled, in the directory `$BUCKYOS_ROOT/local/system_config/` (`$BUCKYOS_ROOT` defaults to `/opt/buckyos`).
- Values are always strings. The system usually writes JSON, but also JWT (signed DID Documents) and PEM (private keys). The structure of a value is a convention of the component that writes it; except for a few keys (for example `users/<user>/profile`, see "Permissions" below), system-config does not check the content of values.
- The prefix `__meta/` is reserved for the service itself: `__meta/schema_version` records the storage format version (currently `1`; when an existing database is opened and the version does not match, the service refuses to start), and `__meta/revision/<key>` records the revision of each key. Clients cannot read or write this prefix, and it does not appear in listings.

Callers in different places reach it at different addresses:

| Caller | Address |
| --- | --- |
| System services on the OOD (kernel services and frame services) | `http://127.0.0.1:3200/kapi/system_config`, direct connection |
| System services on other nodes; apps and Agents on any node | `http://127.0.0.1:3180/kapi/system_config`, forwarded to the OOD by the local NodeGateway (the local cyfs-gateway); in containers, `127.0.0.1` is replaced by the address given by the environment variable `BUCKYOS_HOST_GATEWAY` |
| Browsers and client apps | `/kapi/system_config` under the Zone's public address |

Rust code accesses it through `SystemConfigClient` (`src/kernel/buckyos-api/src/system_config.rs`), usually obtained with the runtime's `get_system_config_client()`; requests automatically carry the session token of the current identity. To read and write its own settings, a service uses the runtime's `get_my_settings()` and `update_my_settings()` and does not need to build key names itself (see [BuckyOS Runtime](../sdk/runtime.md)).

### Interface

| Method | Purpose |
| --- | --- |
| `sys_config_get` | Reads a key, returning the value and its revision |
| `sys_config_set` | Writes a key, overwriting it if it exists |
| `sys_config_create` | Writes only if the key does not exist; fails if it already exists |
| `sys_config_delete` | Deletes a key; fails if the key does not exist |
| `sys_config_append` | Appends a string to the existing value |
| `sys_config_set_by_json_path` | Treats the value as JSON and changes only a few paths in it |
| `sys_config_list` | Lists the direct children under a prefix |
| `sys_config_exec_tx` | Executes a group of write operations atomically, optionally with a revision condition |
| `dump_configs_for_scheduler` | Exports all keys under six prefixes at once; only the scheduler and node-daemon may call it |
| `sys_refresh_trust_keys` | Reloads the trusted public keys and the permission policy |
| `sys_config_resolve_oauth_did` | When someone logs in with an identity from another Zone, resolves the DID of the source Zone |

## Key space

Keys are paths separated by `/`. The top-level branches are `boot`, `devices`, `users`, `security`, `services`, `nodes` and `system`; `resolver` also appears once the Zone's DID resolution service has registered documents. The table below lists the main keys that system components actually read and write:

| Key | Content | Main writer | Main reader |
| --- | --- | --- | --- |
| `boot/config` | The Zone's boot configuration: the Zone DID Document, the list of OODs, verify-hub's public key, etc. | Bootstrap scheduling at first startup | system-config itself (root of trust), the scheduler, DID resolution |
| `devices/<node>/doc` | The device's DID Document (JWT) | node-daemon, which registers it at startup | DID resolution, identity checks |
| `devices/<node>/info` | Device run-time information: CPU, memory, GPU, IP, network observations, etc. | node-daemon, every 30 seconds | The scheduler, which builds nodes from it |
| `users/<user>/settings` | Account master data: type, state, groups, password hash | Initialization, Control Panel | The scheduler, the login flow |
| `users/<user>/doc`, `users/<user>/profile` | The user's DID Document (the unique binding between account and DID); the user's profile | Control Panel; users can change their own profile | Login, identity checks |
| `users/<user>/apps/<app>/spec` | The app's desired state | The installation flow, Control Panel, the scheduler | The scheduler |
| `users/<user>/apps/<app>/install_record` | Installation record | The installation flow | Control Panel |
| `users/<user>/apps/<app>/settings` | The app's own settings | The app itself, management UI | The app itself |
| `users/<user>/agents/<agent>/...` | The Agent's `spec`, `settings`, `profile`, `info` and `install_record`, and the Agent's own private key `key` | Agent installation and management flows | The scheduler, the Agent runtime |
| `security/<user>/key`, `security/verify-hub/key` | Private keys | Initialization, account management | Readable only by the `kernel` role (currently including all system services), OOD devices, root and `su_admin` |
| `services/<service>/spec` | The desired state of a system service | Initialization, management flows | The scheduler |
| `services/<service>/instances/<node>` | The report of the instance on a node | The service itself or node-daemon | The scheduler |
| `services/<service>/info` | Service discovery information: available nodes and ports | The scheduler | Callers, gateway configuration |
| `services/<service>/settings` | The service's own settings | The service itself, management UI | The service itself |
| `nodes/<node>/config` | Node config: which kernel services and app instances this node should run, and the target state of each | The scheduler | node-daemon |
| `nodes/<node>/gateway_info`, `nodes/<node>/gateway_config` | Routing information and configuration of this node's gateway | The scheduler | node-daemon, which writes them for the local cyfs-gateway |
| `nodes/<node>/settings` | The node's adjustable settings | Control Panel | The scheduler |
| `system/rbac/policy` | The dynamically generated part of the permission policy | The scheduler | system-config and every service that does authorization |
| `system/app_registry` | App registry: assigns a sequence number and host name to each app | The installation flow | The scheduler, the installation flow |
| `system/scheduler/snapshot` | Snapshot of the previous scheduling round | The scheduler | The scheduler |
| `system/scheduler/install_plan_executions/<id>` | Execution records of install plans | The scheduler | Control Panel |
| `system/content_registry` | Content handler registry: which app can open which kind of content | The scheduler | Apps, Desktop |
| `system/buckyos_info` | System version, build number, installation and update times | Bootstrap scheduling at first startup; refreshed by system-config after a system upgrade | Control Panel, `buckyos system status` |
| `resolver/cache/<DID>/...` | Documents served by the Zone's DID resolution service, for example the DID Documents of groups and the AppDocs of the Zone's own Apps | msg-center, when it publishes a group DID; control-panel, when it publishes an App on the shelf | DID resolution on the same port |

Two notes:

- The service ID of an app instance is `<app_id>@<user_id>` (AppInstanceId), so instance reports and service info of apps are also placed under `services/`, for example `services/<app_id>@<user_id>/info`.
- To change the system's behavior, change the desired state (the various `spec` keys), not the scheduler's output (`nodes/<node>/config`, `services/<service>/info`). The scheduler's output is derived from its inputs; manual changes may be overwritten in the next round, or may not match the scheduler's snapshot.

## Four categories of data

The last segment of a key name roughly indicates the nature of the data. BuckyOS uses the following four categories again and again:

| Category | Meaning | Examples |
| --- | --- | --- |
| Info | Information reported at run time; written by the reporter, read-only for other roles | `devices/<node>/info`, `services/<service>/instances/<node>` |
| Settings | Configuration that users or administrators can adjust; the system never changes it automatically | `users/<user>/settings`, `services/<service>/settings`, `users/<user>/apps/<app>/settings`, `nodes/<node>/settings` |
| Config | Run-time configuration built automatically by the system; users should not edit it by hand | `boot/config`, `nodes/<node>/config`, `nodes/<node>/gateway_config`, `system/rbac/policy` |
| Doc | Documents that have an issuer, can be verified and are usually read-only | `devices/<node>/doc`, `users/<user>/doc`; an app's AppDoc is also embedded in the app's spec |

There are also two other common kinds of keys: `spec` is a desired state, written by the installation flow or a management entry point and consumed by the scheduler; `profile` is the profile of a user or an Agent, which that user or Agent can change. `services/<service>/info` has info in its name, but it is a result aggregated by the scheduler from instance reports, and by nature it is closer to Config.

The point of these categories is to make clear who is responsible for a piece of data: stale Info means the reporter has a problem; Config that was edited by hand may be overwritten in the next round; the system never touches Settings, so a wrong setting must be changed back by a person. Permissions roughly follow the same division: a service can write its own Info and Settings, and can only read its own spec.

## Consistency: revisions, transactions and caching

system-config has only one service process and one database; on the server side, a global lock protects the storage and requests are executed one at a time. So on the server side, a read always sees all previous successful writes.

Each key has a revision, which is incremented on every write and returned together with the value on read. Besides single-key writes, there are three common ways to write:

- `create` succeeds only if the key does not exist. It suits initialization and prevents overwriting existing data.
- `set_by_json_path` changes only a few paths within a JSON value; for example, the scheduler changes only `/apps/<app_instance_id>` in `nodes/<node>/config`, without touching the other entries in the same document.
- `exec_tx` puts a group of operations (create, update, append, modify by path, delete) in one database transaction: either all take effect or none does. It can carry a condition `main_key = {key, revision}`: at commit, the revision of that key must equal the given value, or the whole transaction is rejected; when the transaction succeeds, the revision of that key is incremented, even if the transaction itself did not write it. This lets `main_key` act as an optimistic lock. For example, the installation flow uses the revision of `system/app_registry` as the condition while writing the registry, the app spec and the installation record together; when several installations run concurrently, only one succeeds, and the others re-read and retry.

All the decisions of each scheduler round are also written back as one `exec_tx`, so nodes never read a "half-written" scheduling result.

When a write (`set`, `create`, `delete`, `set_by_json_path` and `exec_tx`, but not `append`) touches `boot/config` or a key under `system/rbac/`, system-config reloads the trusted public keys and the permission policy right after the commit.

Clients have a cache: `SystemConfigClient` caches only keys under `services/` and `system/rbac/`, for 10 seconds; a write through the same client invalidates the corresponding cache entry. So when another process changes service info or the permission policy, it may take up to 10 seconds for the change to be seen. The permission policy has one exception: when other services do authorization through the runtime, a denial bypasses the cache, re-reads the policy once and decides again (at most once per second per process), so that newly granted permissions take effect quickly. system-config itself reloads the policy right after it is written.

There is currently no change subscription. The scheduler and node-daemon both actively read every 5 seconds; a service that cares about changes to a setting has to decide for itself when to re-read. A few cases have separate event notifications; for example, when node-daemon reports device information, it also publishes a `/devices/<node>/info` event through kevent (the kernel's event notification mechanism) (see [Kernel flow: kevent and kmsg](flow-kevent-kmsg.md)).

> **Planned:** Add change subscription (watch) to the client, so that the cache is refreshed automatically when a value changes, and polling is reduced.

## Permissions

### Identity and RBAC

Every request carries a session token issued by verify-hub (the service for unified login and for issuing session tokens). system-config first verifies the token, then checks the identities on both sides, user and app, against the RBAC policy. Where session tokens, roles and policies come from is covered in [Permissions and privacy](permission-and-privacy.md); this section covers only what is specific to system-config.

The trusted public keys come from verify-hub's public key and the owner's public key in `boot/config`, plus this device's public key. When system-config meets an issuer that is not among them, and the issuer is an administrator-level account (root or an administrator-type account) or a registered OOD or ordinary node, system-config reads the issuer's DID Document from its own database to get the public key, and caches it.

The resource path of key `k` is `obj://config/<k>`. Reads and listings check `read`, every kind of write checks `write`, and each key in an `exec_tx` is checked separately. Rules can use a placeholder with the same name as a role to refer to the requester itself; for example, the `users` role's `obj://config/users/{users}/*` only lets users read keys under their own name, and the `app` role's `obj://config/users/{user}/apps/{app}/settings` only lets an app read and write its own settings. Under the default policy, ordinary users and apps can only read and write keys under their own names, and read the boot configuration and the `info` of each service; the system services under `services/` are currently all in the `kernel` role and can read and write all keys.

Besides RBAC, system-config has a few hard checks:

- Nobody can access keys under `__meta/`;
- Writing `system/buckyos_dev_config` requires sudo;
- A restricted session can only read its own settings and profile, and write its own profile;
- When a caller that is not an identity manager (system services, devices, root and administrator-type accounts) writes `users/<user>/profile`, the DID in the profile must match the one bound in `users/<user>/doc`, and it cannot be removed;
- `dump_configs_for_scheduler` can only be called by the scheduler and node-daemon.

### Bootstrap mode

In a brand-new Zone there is no `boot/config` yet and verify-hub is not running, so nobody can get a session token. At this point system-config is in bootstrap mode: it only accepts assertions signed with this device's private key whose audience (`aud`) is `system-config-bootstrap`. node-daemon uses such assertions to register the device and to run the scheduler with `--boot` to write the initial data. Bootstrap mode closes when the bootstrap scheduling finishes and refreshes the trusted public keys, or when the first valid verify-hub session token arrives, and it never opens again. After that, device assertions keep only two capabilities: reading and listing, and node-daemon writing this device's `devices/<node>/doc` and `devices/<node>/info`. For the complete first-startup process, see [Kernel flow: boot](flow-boot.md).

## High availability

Today, the system-config on each OOD is independent single-machine storage: node-daemon on each OOD starts a local system-config and connects only to that local copy, and OODs do not replicate data between them. Non-OOD nodes do not run system-config; they reach the copy on the OOD through the local NodeGateway.

So what is actually usable today is a Zone with a single OOD. When that OOD is down, the whole Zone's control plane stops, and scheduling, installation and login cannot proceed; instances already running on other nodes are not stopped because of this, and convergence resumes once the OOD is back. When a Zone with multiple OODs starts for the first time, the first OOD waits until the `devices/<node>/info` of all OODs appear in its own database before it runs the bootstrap scheduling, but the other OODs only write to their own local databases, so this step currently never completes.

> **Planned (partly implemented):** A Zone can have 2n+1 OODs, among which system-config forms majority-consensus storage, so that the Zone can still be read and written when any minority of the OODs fail. Implemented so far: OODs discover each other on the LAN, OODs keep rtcp tunnels between them, and the gateway points system-config requests at all OODs (see "How OODs find each other" in [Kernel flow: boot](flow-boot.md)). Not implemented yet: data replication, majority writes, failover.

## Implementation

- `src/kernel/sys_config_service/src/main.rs`: service entry point, kRPC method dispatch, authorization, bootstrap mode, loading of trusted public keys, `dump_configs_for_scheduler`
- `src/kernel/sys_config_service/src/sled_provider.rs`: sled storage, revisions, transactions and conditional commits
- `src/kernel/sys_config_service/src/kv_provider.rs`: the storage interface
- `src/kernel/sys_config_service/src/install_info.rs`: maintenance of `system/buckyos_info`
- `src/kernel/sys_config_service/src/zone_did_resolver.rs`: Zone DID resolution on the same port
- `src/kernel/buckyos-api/src/system_config.rs`: `SystemConfigClient`, the client cache, transaction encoding
- `src/kernel/buckyos-api/src/rbac_config.rs`: the default RBAC model and policy, policy loading and synchronization
- `src/kernel/buckyos-api/src/runtime.rs`: choosing the system-config address, `get_my_settings` / `update_my_settings`, service-side authorization
- `src/kernel/buckyos-api/src/control_panel.rs`: node config structures such as `NodeConfig`, writing instance reports
- `src/kernel/buckyos-api/src/app_mgr.rs`: structures for service specs, instance reports, service info and more
- `src/kernel/buckyos-api/src/app_schema.rs`: the structure of `system/app_registry`
- `src/kernel/buckyos-api/src/app_install.rs`, `src/kernel/buckyos-api/src/app_availability.rs`, `src/kernel/buckyos-api/src/scheduler_client.rs`: naming of installation-related keys
- `src/kernel/scheduler/src/system_config_agent.rs`: generation of `system/rbac/policy`
- `src/kernel/scheduler/src/system_config_builder.rs`: the initial keys written at first startup
- `src/kernel/node_daemon/src/node_daemon.rs`: starting the local system-config, deciding the first OOD, device registration and device information reports
- `src/kernel/node_daemon/src/boot.rs`: mutual discovery of OODs on the LAN
- `src/kernel/node_daemon/src/kernel_mgr.rs`: issuing login assertions for system services
- `src/kernel/scheduler/src/main.rs`: `--boot` bootstrap scheduling
- `src/kernel/scheduler/src/install_plan_executor.rs`: the installation transaction conditioned on the revision of `system/app_registry`
- `src/frame/msg_center/src/group_publication.rs`: writing group DID Documents under `resolver/`
- `src/rbac/` in the buckyos-base repository: RBAC decisions (`enforce`)
- `src/kRPC/src/session_token.rs` in the buckyos-base repository: session tokens and sudo identities

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [system-config Key Reference](../design/arch/system_config_reference.md)
- [BuckyOS Security Arch](<../design/arch/BuckyOS Security Arch.md>)
