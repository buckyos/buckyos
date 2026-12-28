<!-- source: doc/zh_CN/app-layer.md blob: c6283d900c59d78e8925086cf5806f964aa2cd60 -->
# App layer: app categories

This article describes the BuckyOS app layer from an architectural point of view: which types of apps and extension packages there are, who installs each type, where it runs, under which identity, where its permission boundaries are, and where its data goes. It is for contributors and developers who want to understand how the system hosts each kind of app. It does not teach development; to decide which kind of app to build, read [App types: which one to build](../sdk/app-types.md). That article is organized by form of development and this one by package type, and the two describe the same facts in the same way.

## Scope of the app layer

Everything a user can install into a Zone is delivered as a PIKG package, that is, a `.pikg` file. A package's identity is its AppId, and the `app_type` field of the AppDoc (the app's metadata document) in the package determines which type it is and where it lands. The service that receives a type of package and puts its contents where they take effect is called the receiver of that type.

The types fall into two groups:

- App types: `web`, `dapp`, `model`. Installing them produces app instances (AppInstance): `dapp` and `model` are placed on nodes by the scheduler and run there, while `web` is served by the gateway and has no process.
- Non-app types: `agent` (Agent templates), `agent_skills`, `aiws`, `ext_tools`. They produce no app instances; instead, they are installed into a service (Agent management, a particular Agent, aiworkspace) or into a node's tools directory.

There are only two ways to install a package: the command line, and the system's single installation dialog `sysdlg/app_installer`. In Desktop, opening any `.pikg` brings up this dialog, which first checks the package and then goes to the confirmation page for its type.

The `app_type` of an AppDoc has one more value, `service`, which marks the metadata of a built-in system service. It is not a package type and has no `.pikg`; system services ship with the system. See [Frame services](frame-services.md).

## Types at a glance

The type values in the table below match `AppType` in `src/kernel/buckyos-api/src/app_doc.rs`.

| Type (`app_type`) | What it is | Receiver | Scope | Run-time form |
| --- | --- | --- | --- | --- |
| `web` | Static web app | control-panel + scheduler + node-daemon | User; one app instance per user | No process; the gateway serves the files directly |
| `dapp` | App with a backend; the backend is a script or a container image | control-panel + scheduler + node-daemon | User; one app instance per user | Container; in the edition without containers, the script runs on the host |
| `model` | Local weight model (one quantization level of one model) | control-panel + scheduler + node-daemon + local-models | Zone; one instance, bound to one node | Inference engine process on the host |
| `agent` | Agent template | Agent management in control-panel | The user's template library | The template itself does not run; Agents created from it are run by OpenDAN |
| `agent_skills` | skill package: plain-text manuals for an Agent to do one kind of task | That Agent's service (OpenDAN) | A single Agent | Does not run; goes into the Agent's skill directory |
| `aiws` | AiWorkspace controls and templates | aiworkspace | The user's library (an Agent uses its owner's library) | Does not run on its own; used in workspaces |
| `ext_tools` | Extension tools: command-line tool packages on nodes, such as ffmpeg and pandoc | repo-service + scheduler + node-daemon | Zone; every node | Installed to the node's `$BUCKYOS_ROOT/tools/`, for Agents and system services to call |

A few notes:

- `model` has no `.pikg`: its AppDoc and the metadata of its weight packages are published through configuration subscriptions. Installation fetches the metadata by identifier, then downloads and verifies the weights chunk by chunk by object ID.
- Some "kinds" are standards built on existing types, not new types. For example, a Secret garden is a `web` app that follows the `garden` standard, and a Paper template is an `aiws` template in the `paper` category.
- Self-host group extensions and AiWorkspace extensions are ways for apps to integrate with system services; see [Self-host group extensions](../sdk/app-self-host-group.md) and [AiWorkspace extensions](../sdk/app-aiws-extension.md).

> **Planned:** Workflows will become a new package type. `aiws` will also gain data source packages and asset packages.

## Installation: who installs, and the steps involved

### Who can install

The same rule applies to all types:

- Zone administrators can install. In Desktop, and on the command line when logged in with a password, every change requires entering the password again. The command line does not ask for a password when logged in with a private key: the private key already proves who you are, and such a session lasts only 180 seconds and cannot be refreshed.
- An administrator's read-write Agent can install on its owner's behalf without a password, provided that the package's risk level is not `high`. A `high` package requires the owner to confirm with the password.
- Everyone else is refused: non-administrators, non-administrators' Agents, read-only Agents, app sessions and device identities. When an ordinary user needs an app, an administrator installs it under that user's name.

The risk level is computed from the package's source, type and signature. The security level depends on the signer: the package comes with the system, is signed by a trusted publisher, is self-signed by a user of this Zone, is signed by a contact, is signed by someone unknown, or is not signed. Both levels are shown on the confirmation page and written into the installation record.

### Check and submit

Every receiver follows the same conventions:

1. Checking does not change state. A check returns the package's identity, version and type, where it will land, what it will replace, risk items, blocking reasons, and a fingerprint that covers the contents, the target and the parameters. The front door is control-panel's `apps.inspect`.
2. Submission is bound to the check. Submission carries the fingerprint (`apps.submit`); the server recomputes it and refuses if it does not match.
3. The same version rules everywhere. If the package is not installed, it is installed; the same version with the same content does nothing; the same version with different content is refused, and a new version number is required (`--policy local-developer` can override this, but it is accepted only from a command-line session that the administrator logged in to with a private key; any other session that adds this option is refused; during development, you usually just bump the version number); a higher version is an upgrade; a lower version is refused, the only exception being an explicit return to the previous version.
4. Every type can be uninstalled, and what is deleted and what is kept is stated explicitly.

### Installing app types

`web`, `dapp` and `model` go through the same path:

1. control-panel's installer resolves the source, verifies the package and produces an immutable install plan, which an administrator confirms.
2. The scheduler commits the app spec `users/<user>/apps/<AppId>/spec`, the app registry `system/app_registry` and the installation record in one transaction, then derives the node configs, service info, permission policy and gateway configuration.
3. Instances of `dapp` and `model` are written into node configs, and node-daemon on the node downloads the package, deploys and starts it as configured, and reports its run state (for the process, see [Kernel flow: what drives the scheduler](flow-scheduler-loop.md)). `web` has no process: the scheduler places no instance for it and only generates the gateway entries on each node and the permissions for it, and its spec state stays at `new`.

"Installation complete" means that the scheduler has published the configuration; it does not wait for the instance to actually come up. Use `buckyos app status` to follow the progress of deployment and running.

When an app is opened from the desktop, the system first confirms that the app's web entry responds, then issues the login and goes to the app page. Static apps whose files the gateway serves itself are opened directly. When the instance is on the node where Control Panel runs, Control Panel sends an HTTP request to the same local port the gateway forwards to, and any response counts as ready (port forwarding accepts connections before the service in the container starts listening, so checking only whether the port is open is not enough). When the instance is on another node, the run state reported by that node decides. While the app is still starting, the desktop shows that it is starting, retries with backoff for at most 30 seconds, and goes to the page that was being opened as soon as the app is ready; no session is issued while waiting. If the app failed to deploy, failed to start or is stopped, the desktop states the reason directly, and it does the same on a timeout; in each case it offers "Retry" and "View diagnostics" (which opens this app's details in App Service). When the user has no permission or the target is wrong, it does not wait. Upgrades do not roll back automatically: the system keeps the package of the previous version, and `buckyos app rollback` can return to the previous version; data is not rolled back.

Non-app types are received by their own receivers: an `aiws` package has its fingerprint checked by control-panel, is then passed to aiworkspace and installed into the user's library; for `agent_skills`, that Agent's service first produces a plan and then installs, the packages can only be installed into Agents whose owner is an administrator, and they are installed by the owner or by the owner's read-write Agent; `ext_tools` is first stored as is in the Zone's repository, repo-service, and once an administrator enables it, each node installs it by itself.

### Preinstallation

The apps that come with the system are registered in `pre_install_apps` of `system/install_settings`. Once the system services are ready, control-panel treats them as ordinary installation tasks and installs them through the standard installer. Preinstalled apps that the user has deleted are not reinstalled by a system upgrade. The built-in Agent template Jarvis is registered in `agent_templates` of the same item, only as a template; it does not run as an app instance.

## Where it runs

The scheduler decides which node an instance goes on and how it runs (`app_run_mode` in `src/kernel/scheduler/src/app.rs`); node-daemon on the node then picks the concrete runtime based on what is in the package and what the local machine supports (`resolve_runtime` in `src/kernel/node_daemon/src/app_loader.rs`).

| Run-time form | Applies to | Who runs it |
| --- | --- | --- |
| Served by the gateway | `web` | The web pages in the package are a directory package; cyfs-gateway on each node serves the files directly, with no process |
| Docker container | `dapp` with an `<arch>_docker_image` sub-package | node-daemon starts it with Docker, one container per instance |
| Script in a Worker container | `dapp` with a `script` sub-package | The system's Worker image (`paios/aios`): TypeScript and JavaScript run with Deno, and Python is also supported; one container per instance |
| Script on the host | `dapp` scripts in the edition without containers | The node's own Deno runs them directly; only TypeScript and JavaScript are supported |
| Agent in a Worker container | Agents | OpenDAN in the container, one container per Agent |
| Agent on the host | In the edition without containers, the Zone owner's Agents | `bin/opendan/opendan` on the node, provided that the Agent's default execution environment is this node and that the node is open to the owner's Agents |
| Inference engine process | `model` | node-daemon's model runtime; the engine comes from the extension package `ext-model-loader` |

Placement rules: app instances are placed only on OOD or Server nodes whose state is Ready; those that need containers are placed only on nodes that support containers; `model` is bound to one node by the scheduler according to the memory pool capacity of each node.

Whether a Zone has containers is decided by the product configuration (`etc/product.json` in the installation directory). The full edition (`full`) supports all forms. Among app types, the edition without containers (`lite`) accepts only static web apps, script host apps preinstalled by the product, and the user's own script host apps (those whose AppDoc owner is the user they are installed for), with the scripts running on the host; `model`, `aiws` and `ext_tools` are accepted by both editions. The edition without containers runs at most one Agent at a time across the whole system (`max_running_agents` is 1 in the product configuration); the full edition has no limit.

Each app instance gets a sequence number `app_index` in the registry (starting from 1). Its `www` service listens on the node at `10000 + app_index × 16` (if this comes out as 10080, 10081 is used instead), and other services use the ports declared in the AppDoc. Users do not access these ports directly but through subdomains: the Zone owner's instance is at `https://<app-name>.<zone-domain>/`, and other users' instances at `<app-name>-<username>`; the gateway routes them to the instance. The `shortcuts` in the gateway settings `services/gateway/settings` can also point a host name directly at an app instance or a system service; by default there is only one: `_` (the Zone domain itself) points to control-panel.

> **Planned:** node-daemon reserves a virtual machine runtime (`RuntimeType::Vm`) for apps that have neither a container image nor a script; it is not implemented yet.

## Identity

| Identity | Form | Notes |
| --- | --- | --- |
| AppId | A reversible form of the app's DID; for example, `did:bns:buckyos-systest.buckyos` corresponds to `buckyos-systest.buckyos.bns.did`, and `did:web:filebrowser.buckyos.ai` to `filebrowser.buckyos.ai` | Identifies an app. Installation records and the decision "is this the same package" use the AppId; display names and short names on the command line are only for display |
| AppInstanceId | `<AppId>@<user>` | Identifies one user's copy of an app. When different users install the same app, they get different instances, different subdomains and different data directories |
| Agent | Its own DID; the AgentId is its reversible form | When an Agent is created, the system builds an app from the chosen template, and that app's DID is the Agent's DID, so its AppId equals the AgentId and its instance is `<AgentId>@<owner>` |
| System service | `system:<service_name>` | A service that ships with the system; not an app |

An Agent's identity is neither its runtime app nor its template. The template's AppId (for example `jarvis.buckyos.bns.did` for Jarvis) identifies only the template; the Agent's own AgentSpec is stored in `users/<owner>/agents/<AgentId>/spec`, and the binding in it ties the Agent to the app instance and service name that run it. The permission policy keeps them apart too: the runtime app is `app:<AgentId>`, and the Agent's own DID is a separate principal.

Where an Agent executes commands (its execution environments) and where the Agent itself runs are two different things: besides the private execution environment that the Agent lives in, the owner can also open their own nodes to the Agent through the Node Executor. See [xllm: Agent Runtime](xllm-agent-runtime.md#execution-environments).

## Permission boundaries

Every request from an app carries identities on two sides: which user is using it, and which app (`app:<AppId>`). When a service checks with the permission policy, the request is allowed only if both sides are. So an app can at most do what "this user can do and this app is also allowed to do".

The default policy limits the permissions of the `app` group to the app's own scope: read and write its own settings and run-time information under `users/<user>/apps/<AppId>/`, only read its own spec, read the global boot configuration and the `info` of each service, and manage its own buckets `obj://bucket/user/<AppId>/…`. Agents come in two kinds, according to their own settings: the runtime app `app:<AgentId>` of a read-write Agent belongs to four groups, `app`, `agent`, `agent_runtime` and `agent_read_write`, and the Agent's own DID belongs to `agent`; the runtime app of a read-only Agent belongs only to `agent_read_only`, and can neither write nor install packages. For the rules of each group, see [Permissions and privacy](permission-and-privacy.md).

The AppDoc declares the extra permissions the app needs (`permissions`). Two of them are currently checked by the system: sending system notifications to users requires declaring `msg-center/notify` (msg-center checks that it is declared and approved and that the user has not turned it off), and an Agent reading and writing its owner's home directory requires declaring `user/home` (this applies only to Agents, and decides whether the owner's home is mounted read-only or read-write). At installation, required permissions and the notification permission are selected by default, and the administrator decides on the rest; approved permissions are written into the app spec. Upgrades keep the permissions already approved; permissions newly declared by a new version must be explicitly agreed to (`--grant-new-permissions` of `buckyos app install` and `app upgrade`).

The container is the isolation boundary between an app and the host: inside a container, only the mounted directories are visible; for which ones, see "What app containers can see" in [Paths and ports](../sdk/enterprise/paths-and-ports.md). Note that script host apps in a Worker container get the whole of `$BUCKYOS_ROOT/storage/` (read-write) and `etc/` (read-only) mounted. In the edition without containers, the user's own script host apps are restricted by Deno's permission flags: they can access the network and read environment variables, can only read their own package directory, can only read and write their own data, cache and log directories, and cannot start subprocesses; script host apps preinstalled by the product run with the wider permissions that the product configuration gives them; Agents on the host have no such isolation and rely only on checks on the server side.

## Where data goes

| Type | Data location |
| --- | --- |
| `dapp` | Data directory `$BUCKYOS_ROOT/data/home/<user>/.local/share/<AppId>/`, mounted at the same path in the container; cache directory `data/cache/<user>/<AppId>/`; Docker apps also have a temporary directory `/tmp/buckyos/<user>/<AppId>/`, which is `/tmp` in the container; settings in `users/<user>/apps/<AppId>/settings` in system-config; apps that need a database declare RDB instances in the spec; objects go into the app's buckets |
| `web` | No directory on the server side. The pages read and write their own settings and buckets through the SDK, with the app's identity |
| Agent | The AgentRootFS is at `$BUCKYOS_ROOT/data/home/<owner>/agents/<AgentId>/`; settings, profile and run-time information are under `users/<owner>/agents/<AgentId>/` |
| `model` | Weights under `$BUCKYOS_ROOT/data/cache/local-models/weights/` on the bound node, registered in NamedStore |
| `aiws` | Each user's library in aiworkspace |
| `agent_skills` | The skill directory in that Agent's AgentRootFS |
| `ext_tools` | `$BUCKYOS_ROOT/tools/` on each node; what containers see is a separate, read-only Docker volume mounted at `/opt/buckyos/tools` |

When uninstalling an app type, you must explicitly choose whether to keep or delete the data (`buckyos app uninstall <app> --data retain` or `--data delete`). If the data is kept, the spec is marked as deleted, and the sequence number and host name in the registry, as well as the data, are kept and reused on reinstallation; if it is deleted, the app's data directory and cache directory, instance volumes and buckets are deleted on the node where the app runs; in both cases, the settings, spec and installation record in system-config, and the packages downloaded into the node's package store, are left in place.

Uninstalling other types: an `aiws` package is removed from the user's library, and the control definitions already brought into workspaces and the workspaces created from its templates are not affected; uninstalling `agent_skills` removes the skills that the package brought; once `ext_tools` is disabled, each node deletes its files, and the package in the repository is kept; an Agent template cannot be deleted while Agents still use it, and Agents already created are not affected by deleting the template.

## Implementation

- `src/kernel/buckyos-api/src/app_doc.rs`: `AppDoc` and `AppType`
- `src/kernel/buckyos-api/src/app_identity.rs`: `AppId`, `AppInstanceId`, `AgentId`
- `src/kernel/buckyos-api/src/app_schema.rs`: the app registry `AppRegistry`, `AgentSpec`, Agent runtime settings, `native_agent_node`, `NodeExecutionSpec`
- `src/kernel/buckyos-api/src/app_mgr.rs`: `AppServiceInstanceConfig`, `AppRunMode`
- `src/kernel/buckyos-api/src/app_availability.rs`: the key of the app spec, `users/<user>/apps/<AppId>/spec`
- `src/kernel/buckyos-api/src/permission.rs`: app permission scopes
- `src/kernel/buckyos-api/src/product.rs`: product editions and the admission rule `admit_app_with`
- `src/kernel/buckyos-api/src/pikg_trust.rs`: security level, risk level, version rules
- `src/kernel/buckyos-api/src/rbac_config.rs`: default permissions of groups such as `app` and `agent`
- `src/product/full.json`, `src/product/lite.json`: capabilities of the two product editions
- `src/frame/control_panel/src/app_install_frontdoor.rs`: the installation front door and "who can install" (`require_package_actor`)
- `src/frame/control_panel/src/app_install_planner.rs`: install plans and default permissions
- `src/frame/control_panel/src/pre_install_reconciler.rs`: preinstallation
- `src/frame/control_panel/src/agent_mgr.rs`: Agent templates and building Agents
- `src/kernel/scheduler/src/app.rs`: deciding how an app runs, `app_run_mode`
- `src/kernel/scheduler/src/system_config_agent.rs`: gateway entries for static web apps, and the permission policy for apps and Agents
- `src/kernel/scheduler/src/scheduler.rs`: node filtering and port allocation
- `src/kernel/node_daemon/src/app_loader.rs`: runtime selection on the node (`resolve_runtime`), container mounts, app login credentials
- `src/kernel/node_daemon/src/model_runtime/`: running model inference engines
- `src/kernel/node_daemon/src/ext_tools.rs`: installing extension tools on nodes
- `src/rootfs/etc/scheduler/boot.template.toml`: registration of preinstalled apps and built-in Agent templates
- `src/frame/opendan/`: the Agent loader OpenDAN
- `src/frame/aiworkspace/`: the receiver of `aiws` packages
- `src/kernel/buckyos-api/src/app_lifecycle.rs`: uninstall cleanup requests and reports, `app_owned_data_paths`
- `src/frame/control_panel/src/app_installer.rs`: the `apps.*` methods, stopping and uninstalling
- `src/frame/control_panel/src/sys_auth_backend.rs`: the readiness check before an app is opened, `app_launch_wait`
- `src/frame/desktop/src/app/web-frame/launch.ts`: waiting and timeout when the desktop opens an app
- `src/frame/control_panel/src/app_install_engine.rs`: the fingerprint of install plans
- `src/frame/control_panel/src/aiws_pkg.rs`: passing `aiws` packages to aiworkspace
- `src/frame/desktop/src/sysdlg/app_installer/`: the single installation dialog
- `src/frame/opendan/src/skill_packages.rs`: installation rules for skill packages
- `src/frame/msg_center/src/notify_apps.rs`: checking the `msg-center/notify` permission
- `src/kernel/scheduler/src/install_plan_executor.rs`: allocation of sequence numbers and host names in the registry
- `publish/aios/entrypoint.sh`: choosing Deno or Python by entry point in the Worker image

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [PIKG type registry](../design/pikg/types.md)
- [PIKG documentation overview](../design/pikg/README.md)
- [BuckyOS app lifecycle and the responsibilities of the infrastructure](<../design/app_service/BuckyOS App基础设施职责边界.md>)
- [paios container requirements](../design/app_service/paios容器需求.md)
- [Apps in buckyos (old draft)](<../design/sdk/buckyos app.md>)
