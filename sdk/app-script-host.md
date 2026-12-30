<!-- source: sdk/zh_CN/app-script-host.md blob: e23d6b46152940e6fe66c9ead3f11d776fe37e53 -->
# Script host apps

A script host app is an app executed by the script runtime that the system provides: you deliver TypeScript (or Python) source code, and the system prepares the runtime environment, starts the process and restarts it after a crash. You do not need to build a container image yourself. This article is for developers who want to build apps with backend logic on BuckyOS. After reading it you will know who executes a script host app, what environment it runs in, how its entry point is determined, what the process can see and access, its lifecycle and logs, and the complete steps from writing code to packaging and installing.

If your app is frontend only, see [Static web apps](app-static-web.md); if you already have a server program or a Docker image, see [Porting an existing app](app-port-existing.md). For a comparison of the types, see [App types: which one to build](app-types.md).

## The big picture: how a script host app gets running

A script host app is a kind of `dapp`: its AppDoc (the app's metadata document, signed by the publisher) has `dapp` in `categories`, and the package has a subpackage named `script` that holds your source code.

After installation, the app becomes an app instance of some user in the Zone (a group of devices the user owns). The scheduler decides which node the instance goes on and how it runs; the app loader inside node-daemon on that node (the converging process on each node that brings the machine to its target state) is what actually starts it.

```mermaid
flowchart LR
  A[".pikg installation"] --> B["Scheduler: assigns node, port, subdomain"]
  B --> C["node-daemon's app loader"]
  C -->|Node supports containers| D["Container mode: runs in the system Worker image"]
  C -->|Node does not support containers| E["Native mode: runs directly on the node's own Deno"]
```

The node decides between the two ways of running; the developer does not need to choose, and cannot:

| | Container mode | Native mode |
| --- | --- | --- |
| When | The node has a container runtime (the usual case) | The node has no container runtime, for example BuckyOS Desktop Lite (product edition `lite`) |
| Run by | The system's Worker image (`paios/aios`), one container per app instance | The node's own Deno: `$BUCKYOS_ROOT/libexec/buckyos-tool/runtime/deno` |
| Supported languages | TypeScript / JavaScript (Deno), Python | Only TypeScript / JavaScript (Deno) |
| Process permissions | Unrestricted inside the container (`deno run --allow-all`) | Deno permissions narrowed to the app's own directories (see below) |
| Which apps can run | Any script host app that installed successfully | Script host apps preinstalled in the product manifest; on the Lite edition, also the user's own script host apps |

`$BUCKYOS_ROOT` is the runtime directory, `/opt/buckyos/` by default.

The limits of native mode come from the admission rules of the product edition:

- The Lite edition only accepts the user's "own" script host apps: the AppDoc's `owner` must be the user it is installed for, the package has only one `script` subpackage, and the entry point is a file Deno can run (`.ts`, `.tsx`, `.mts`, `.cts`, `.js`, `.jsx`, `.mjs`, `.cjs`). Python entry points are rejected.
- On systems that are not the Lite edition, nodes without a container runtime only run the script host apps preinstalled in the product manifest; other script host apps are refused at startup on such nodes.

So to make your app run on every kind of node, write it in TypeScript and use a `.ts` entry point.

## Package structure

The project directory of a script host app:

```
hello-script/
├── dapp_meta/
│   ├── app.json        App metadata (generates the AppDoc)
│   └── pikg.json       Packaging configuration: which directory the script subpackage comes from
└── dist/               Content of the script subpackage, packed as-is
    ├── main.ts         Entry point
    ├── deno.json       Marks this as a TypeScript app; also holds the import map
    └── buckyos_script.json   Optional: names the entry point
```

`dapp_meta/` can be generated with `buckyos pikg init` (see "From zero to installed" below), after which you add the service endpoints by hand.

### app.json

A minimal working `app.json`:

```json
{
  "schema_version": 1,
  "did": "did:bns:hello-script.alice",
  "name": "hello-script",
  "version": "0.1.0",
  "owner": "did:bns:alice",
  "author": "did:bns:alice",
  "show_name": "hello-script",
  "categories": ["dapp"],
  "permissions": [],
  "selector_type": "single",
  "service_config_tips": {
    "service_endpoints": {
      "www": {
        "protocol": "http",
        "inner_port": 3000,
        "required": true,
        "expose": { "route": { "type": "web" }, "scope": "", "allow_guest": false }
      }
    }
  }
}
```

Key points:

- `service_endpoints` declares the services the app provides. `www` is the main service; when there is only one service, it is the main service.
- `inner_port` is the port the app listens on inside the container. The port actually listened on is given by the environment variable `BUCKYOS_SERVICE_PORT` (see below); do not hard-code it.
- `expose.route.type: "web"` means the service is offered over HTTPS through the gateway on a subdomain: a subdomain is assigned at installation (`web_hosts` in the output of `buckyos app status`, usually the app name), and users reach it at `https://<subdomain>.<Zone domain>/`.
- The endpoint's `required`, and `expose`'s `scope` and `allow_guest`, must be written out even when they take default values (write an empty string for `scope` when there is no particular scope). If you leave them out, packaging succeeds, but installation fails at validation with the `appdoc_binding` check.
- `allow_guest` says whether guests who are not logged in may access this entry. When it is `false`, the gateway sends requests that are not logged in to the Zone's login page.
- `permissions` lists the system permissions the app requests; each item is `{ "scope_path": ..., "required": ..., "exp": ... }`. For the permission model, see [Permissions and privacy](../doc/permission-and-privacy.md).

In `service_config_tips` you can also request buckets (`buckets`), a storage quota (`storage_quota_mib`) and so on; see `src/apps/sys_test/dapp_meta/app.json`.

### pikg.json

```json
{
  "schema_version": 1,
  "output_dir": "../dapp_dist",
  "pikg_file": "hello-script-0.1.0.pikg",
  "sub_pkgs": {
    "script": { "required": true, "source": { "type": "path", "path": "../dist" } }
  }
}
```

`sub_pkgs.script.source` points to the source directory; at packaging time the whole directory goes into the `script` subpackage.

## How the entry point is determined

The entry point is looked up in the following order, the same in both modes:

1. `entry` in `buckyos_script.json` at the package root, for example `{"entry": "main.ts"}`. It must be a relative path inside the package, and the file must exist.
2. If none is given, the first existing file among the candidate names. TypeScript: `main.ts`, `start.ts`, `index.ts`, `main.tsx`, `start.tsx`, `index.tsx`; Python: `main.py`, `start.py`, `__main__.py`. When there is a `deno.json` or `deno.jsonc`, only the TypeScript candidates are searched; otherwise, when there is a `pyproject.toml` or `requirements.txt`, only the Python ones; when there is neither, both groups are searched.

How the entry point is run is decided differently in the two modes:

- Native mode goes by the entry point's extension: extensions Deno can run are run with the node's Deno; anything else (including `.py`) is not run.
- Container mode determines the language from the files in the package, not from the entry point's extension: a `deno.json` or `deno.jsonc` means TypeScript; otherwise a `pyproject.toml` or `requirements.txt` means Python; otherwise it looks for TypeScript candidate files, then Python ones. If the language cannot be determined, startup fails, for example when `buckyos_script.json` points the entry at `server.ts` but the package has no `deno.json`.
  - TypeScript: when there is a `deno.json`, it first prefetches dependencies with `deno cache`, then runs `deno run --allow-all <entry>`.
  - Python: it creates a virtual environment in the instance volume (`/opt/buckyos/instance/venv`), reinstalls dependencies when `pyproject.toml` or `requirements.txt` changes, then runs the entry point with that environment's `python`.

So a TypeScript app puts a `deno.json` at the package root (with no configuration, `{}` is enough), and adds `buckyos_script.json` only when the entry point is not one of the candidate names.

### Bundle dependencies with the package

The network is not always available at startup, and in native mode the Deno cache directory starts out empty. Dependencies are best put into the package at build time: turn on `vendor` in `deno.json`, and `deno cache` at build time places `jsr:` and `npm:` dependencies in the `vendor/` directory inside the package.

For BuckyOS's TypeScript SDK (the npm package `buckyos`), you can copy its build output into the package and point an import map at it. For example, copy the SDK's `dist/` to `dist/vendor/buckyos/`, and write in `deno.json`:

```json
{ "imports": { "buckyos/node": "./vendor/buckyos/node.mjs" } }
```

`src/apps/sys_test/` is a complete example: its `prepare.mjs` copies only the modules that the SDK's `dist/node.mjs` actually uses, and vendors the `jsr:` dependencies into the package, so it starts even with no network and an empty cache.

## Runtime environment: what the process sees

### Environment variables

The identity and address variables (`BUCKYOS_APP_ID`, `BUCKYOS_APP_DID`, `BUCKYOS_APP_INSTANCE_ID`, `BUCKYOS_OWNER_USER_ID`, `BUCKYOS_APP_TOKEN`, `BUCKYOS_DATA_DIR`, `BUCKYOS_HOST_GATEWAY`, `BUCKYOS_KEVENT_DAEMON_ADDR`, `BUCKYOS_ZONE_CONFIG`, `BUCKYOS_THIS_DEVICE`) are the same as for all apps; for their meaning, see [the environment variable protocol of BuckyOS Runtime](runtime.md#environment-variable-protocol). Script host apps also receive:

| Variable | Meaning |
| --- | --- |
| `BUCKYOS_SERVICE_PORT` | The port the main service must listen on |
| `BUCKYOS_APP_TYPE` | `script` for script host apps |
| `BUCKYOS_PKG_DIR` | The package directory containing the entry point |
| `BUCKYOS_LOG_DIR` | The directory where the app writes its own log files |
| `BUCKYOS_STORAGE_DIR` | This instance's own storage directory (see "Directories" below) |
| `SCRIPT_APP_ID`, `SCRIPT_PACKAGE_ROOT`, `SCRIPT_DATA_ROOT` | App identifier, package directory, data directory, for older scripts |

`BUCKYOS_HOST_GATEWAY` is `host.docker.internal` (pointing to the host) in container mode, and `127.0.0.1` in native mode.

### Ports and network

The app only needs to listen on `BUCKYOS_SERVICE_PORT` on `0.0.0.0`; this works in both modes:

- In container mode it is the `inner_port` (for example 3000), and the host maps the port assigned to the instance onto it. The mapping is on all of the host's addresses, so devices that can reach this node can access the app directly at `http://<node address>:<instance port>/`, bypassing the gateway's login check. If the app's interfaces must not be public, check callers yourself, or block these ports with a firewall (for the port range, see [Paths and ports](enterprise/paths-and-ports.md#app-ports)).
- In native mode it is the port assigned to the instance itself. The loader checks whether the app is ready through `127.0.0.1:<port>`: if, 120 seconds after startup, it still accepts no connections on this port, the instance state reports a `not_listening` error.

Start listening only once the app is ready to handle requests. When a user opens the app from the desktop, the desktop waits for this port to answer an HTTP request (any status code counts) before it enters the app, for at most 30 seconds. If startup work such as logging in to services or initializing the database is done before listening, the user does not see a gateway error; but if the app is still not listening after 30 seconds, the user sees that it "has not finished starting".

The gateway forwards requests for `https://<subdomain>.<Zone domain>/` to this port. The app does not need to handle TLS or certificates itself.

System services are reached through this node's NodeGateway: `http://$BUCKYOS_HOST_GATEWAY:3180/kapi/<service name>`. System services use the kRPC protocol among themselves, mounted under `/kapi/<service_name>`; for the process, see [kRPC end to end](../doc/flow-krpc.md).

### Directories

Mounts in container mode:

| Path in the container | Location on the host | Access | Purpose |
| --- | --- | --- | --- |
| `/mnt/buckyos/pkg` | The installed package | Read-only | The package's original content |
| `/opt/buckyos/instance` | One Docker volume per instance, `buckyos-instance-<instance key>` | Read-write | Working copy, dependency caches (Deno cache, Python virtual environment) |
| The value of `BUCKYOS_DATA_DIR` (`$BUCKYOS_ROOT/data/home/<owner>/.local/share/<app_id>`) | The same path | Read-write | Persistent data |
| `/opt/buckyos/logs` | `$BUCKYOS_ROOT/logs/apps/<instance key>` | Read-write | The app's own log files |
| `/opt/buckyos/storage` | `$BUCKYOS_ROOT/storage/apps/<instance key>` | Read-write | This instance's own storage directory |
| `/opt/buckyos/etc` | `$BUCKYOS_ROOT/etc` | Read-only | System configuration |
| `/opt/buckyos/tools` | The extension tools volume | Read-only | Extension tools such as ffmpeg and pandoc; `bin/` is added to `PATH` |

At each start, the entry script syncs `/mnt/buckyos/pkg` to the working copy in the instance volume (`/opt/buckyos/bin/<app_id>` points to it), and the process runs in the working copy.

Write data only to `BUCKYOS_DATA_DIR`: it is kept across app upgrades and restarts. The content of the instance volume is a cache and can be rebuilt. `/opt/buckyos/storage` is this instance's own storage directory, not the node's `storage/`: it does not show the node's NamedStore or other instances. Choosing to delete data at uninstall deletes it too. To save objects, use system services (such as buckets).

When the node has SELinux enabled (for example in the Enforcing mode that Fedora and RHEL use by default), a container can write only to files labeled `container_file_t`. Each time Docker starts the container, it gives the read-write host directories in the table above this label (mount option `z`), so files restored from a backup or moved in from elsewhere are also relabeled at the next start. Read-only mounts keep their labels.

In native mode there are no mounts: the process sees these directories on the node directly, and Deno permissions only allow:

- the network (`--allow-net`) and environment variables (`--allow-env`);
- reading: the package directory, and the four directories below;
- reading and writing: the data directory (`BUCKYOS_DATA_DIR`), the cache directory (`$BUCKYOS_ROOT/data/cache/<owner>/<app_id>`, with the Deno cache `DENO_DIR` under it), the log directory (`$BUCKYOS_ROOT/logs/apps/<instance key>`), and the storage directory (`BUCKYOS_STORAGE_DIR`, `$BUCKYOS_ROOT/storage/apps/<instance key>`).

The process cannot start subprocesses, and cannot see other files on the node. Preinstalled script host apps use the permissions listed for them in the product manifest.

The "instance key" is the SHA-256 hex value of the app instance identifier `<AppId>@<owner>`, which you can compute yourself:

```bash
printf '%s' 'hello-script.alice.bns.did@alice' | sha256sum
```

## Identity and calling system services

`BUCKYOS_APP_TOKEN` is not a session token but a login assertion issued by the node. After starting, the app first uses it to obtain, from verify-hub (the unified login service), a session token and a refresh token bound to this app instance: call `login_by_jwt` on `http://$BUCKYOS_HOST_GATEWAY:3180/kapi/verify-hub`, with the target `{ "kind": "app", "app_instance_id": "<app_id>@<owner>" }`. Renewal after that is left to the SDK.

With the current version of the TypeScript SDK, you must exchange the tokens yourself first, then hand `sessionToken` and `refreshToken` to `initBuckyOS`: if you initialize directly as `AppService`, the SDK checks the login assertion as a session token and reports an error. For the code, see [the server-side example in Prefer TypeScript for development](typescript-first.md#minimal-example-the-server-side-of-a-script-host-app); `bootstrapSdk` in `src/apps/sys_test/main.ts` does the same. Languages without the SDK can call verify-hub directly with the same protocol. For other uses of the SDK, see [BuckyOS Runtime](runtime.md).

Right after the app starts, NodeGateway or verify-hub may not be ready yet. Retry on connection failures and on 502, 503 and 504; report 401, 403 and rejected credentials as errors right away. This is what sys_test does.

The app calls system services as an "app instance". What it can do is decided by the permissions the system grants to this instance, which is not the same as what its owner can do.

## Lifecycle

- Start: after installation, node-daemon on the node starts the app in its next converge round. node-daemon periodically (about every 5 seconds) checks which apps should run on the machine, and restarts those that have stopped or exited.
- Container mode: the container runs with `--rm` and no Docker restart policy; when the process exits, the container is deleted with it, and node-daemon creates it again.
- Native mode: if the process exits within 500 milliseconds of starting, that start counts as a failure, and the error includes the last few lines of the log. After consecutive failures, the delay before the next attempt starts at 5 seconds and doubles, up to 300 seconds. Installing a new version, rolling back, stopping or restarting the app starts the count over, without waiting out that delay.
- Before each start, the loader checks again that the run configuration is up to date, and that the product edition still allows this app to run.
- Manual operations: `buckyos app stop <app>`, `buckyos app start <app>`, `buckyos app restart <app>`; `buckyos app status <app>` shows the run state, the subdomain and the available operations. For `<app>`, write the AppId (such as `hello-script.alice.bns.did`) or the App DID; writing only `hello-script` is taken as `did:bns:hello-script` and is not found. While a previous operation has not finished, new operations are rejected (`APP_MUTATION_IN_PROGRESS`); wait a moment and try again.
- Upgrade: install a package with a higher version (`buckyos --yes app install ./hello-script-0.2.0.pikg`). An upgrade interrupts the service (`upgrade_interrupts_service` is `true` in the output of `app status`), and the data directory is kept. Versions can only go up: the same version with different content, or a lower version, is rejected. To go back to the previous version, use `buckyos app rollback <app>` (the data does not roll back).
- Uninstall: `buckyos --yes app uninstall <app> --data retain|delete`; `--data` is required. `delete` removes the data directory, cache directory, log directory and instance volume; the app's settings in system-config (`users/<owner>/apps/<app_id>/settings`) are not deleted. By default the command waits at most 30 seconds (change it with `--timeout`); when it reports `TIMEOUT`, the uninstallation continues in the background; confirm with `app status`.

## Logs

`buckyos log` only reads the logs of system services and cannot see app logs. App logs are on the node:

- Container mode: standard output and standard error go to the container log; view them with `docker logs buckyos-app-<subdomain>` (for example `docker logs buckyos-app-buckyos-systest`). Log files the app writes itself go in `BUCKYOS_LOG_DIR` (`/opt/buckyos/logs`), which is `$BUCKYOS_ROOT/logs/apps/<instance key>/` on the host.
- Native mode: standard output and standard error are written to `$BUCKYOS_ROOT/logs/apps/<instance key>/native.log`. If this file is larger than 16 MiB when the process starts, the old content is rotated to `native.log.1`.

## From zero to installed

The steps below are done on a development machine with the `buckyos` CLI and Deno installed. For preparing the development environment and connecting the CLI to a Zone, see [Setting up the development environment](dev-environment.md).

### 1. Write the entry point

`dist/main.ts`:

```ts
const port = Number(Deno.env.get("BUCKYOS_SERVICE_PORT") ?? "3000");
Deno.serve({ hostname: "0.0.0.0", port }, (req) => {
  const url = new URL(req.url);
  return new Response(`hello from ${Deno.env.get("BUCKYOS_APP_ID") ?? "dev"}: ${url.pathname}\n`);
});
```

`dist/buckyos_script.json`:

```json
{ "entry": "main.ts" }
```

### 2. Run locally

```bash
cd dist
deno check main.ts
BUCKYOS_SERVICE_PORT=38517 deno run --allow-net --allow-env main.ts
# In another terminal
curl http://127.0.0.1:38517/abc      # → hello from dev: /abc
```

When running locally there are no variables such as `BUCKYOS_APP_TOKEN`; the code should give a clear message when they are missing.

### 3. Generate metadata and package

In the project root:

```bash
buckyos --non-interactive pikg init . --name hello-script --owner did:bns:alice --kind script --source ./dist
```

It generates `dapp_meta/app.json` and `dapp_meta/pikg.json`. The generated `service_config_tips` is empty; add the `www` service endpoint to `app.json` as described above. Then:

```bash
buckyos pikg doctor dapp_meta      # Check the metadata and build output
buckyos pikg build dapp_meta       # Generate dapp_dist/
buckyos pikg pack dapp_dist        # Pack and validate, producing dapp_dist/hello-script-0.1.0.pikg
buckyos pikg info dapp_dist/hello-script-0.1.0.pikg
```

`pikg info` shows `app_type: "dapp"`, and `pkg_list.script` is `all.script.hello-script.alice.bns.did#0.1.0`. These commands work only locally and do not connect to a Zone; if the CLI is configured with `--profile`, do not pass it when running them.

Replace `owner` with your own DID. On the Lite edition, `owner` must be the user who installs this app.

### 4. Install

For the first installation, generate an install plan first, then install according to the plan:

```bash
buckyos app fetch ./dapp_dist/hello-script-0.1.0.pikg --plan ./hello.install-plan.json
buckyos --yes app install ./dapp_dist/hello-script-0.1.0.pikg --plan ./hello.install-plan.json
buckyos app status hello-script.alice.bns.did
```

Before installing, the command prints the precheck results and asks for confirmation; in a script, add `--yes`. Once `app status` shows `READY`, use the subdomain in `web_hosts` to open `https://<subdomain>.<Zone domain>/`.

Only the Zone administrator, or the administrator's Agent in read-write mode, can install apps. An administrator logged in with a private key installs directly; when logged in with a password, they enter the password once more before submitting. When the package's risk level is high (for example, unsigned, or from an unknown publisher), an Agent cannot install it directly and needs the administrator's password.

### 5. Debug

- Check the state: `buckyos app status <app>`.
- Check the logs: `docker logs buckyos-app-<subdomain>` in container mode, `native.log` in native mode.
- After changing the code: bump the version number, repackage, then upgrade with `buckyos --yes app install <new .pikg>`. Changed content under the same version number is rejected.

The `--policy local-developer` option of `app install` allows overwriting the same version, but it is accepted only from a command-line session that the administrator logged in to with a private key (see [Setting up the development environment](dev-environment.md)); with a password login or a control panel sudo session it is refused with `POLICY_NOT_ALLOWED`. Without a private key, bump the version number.

A more complete reference is the built-in `buckyos-systest` (source `src/apps/sys_test/`): it is a script host app that logs in as AppService with the SDK, serves interfaces under `/sdk/appservice/` in its backend, and ships a frontend page built in `web/` with the package.

## Implementation

- `src/kernel/node_daemon/src/app_loader.rs`: the app loader, which chooses how to run; the Worker container in container mode (mounts, environment variables, port mapping), and Deno startup, environment variables and permissions in native mode
- `src/kernel/node_daemon/src/native_app.rs`: starting, stopping, readiness checks, failure backoff and log rotation of native processes
- `src/kernel/node_daemon/src/run_item.rs`: how node-daemon converges run items (deploy and start if missing, start if stopped)
- `src/kernel/node_daemon/src/node_daemon.rs`: node-daemon's converge loop
- `publish/aios/entrypoint.sh`: the entry of the Worker image: syncing the working copy, detecting the language, finding the entry point, running Deno or Python
- `src/kernel/buckyos-api/src/product.rs`: product editions, admission rules, `buckyos_script.json` and entry candidates, the entry interpreter in native mode
- `src/kernel/buckyos-api/src/app_identity.rs`: AppId, AppInstanceId and the instance key (`runtime_key`)
- `src/kernel/buckyos-api/src/app_doc.rs`: the fields of AppDoc, `service_endpoints` and `expose`
- `src/kernel/buckyos-api/src/pikg_trust.rs`: the package's risk level and version rules (upgrade, same version, downgrade)
- `src/frame/control_panel/src/app_install_driver.rs`: validation at installation (`appdoc_binding` and others)
- `src/product/full.json`, `src/product/lite.json`: the manifests of the two product editions
- `src/kernel/scheduler/src/app.rs`: how a script host app runs (container or native)
- `src/kernel/scheduler/src/install_plan_executor.rs`: subdomain assignment at installation
- `src/frame/control_panel/src/app_install_frontdoor.rs`: who can install, the restrictions on sudo and Agents, `--policy` accepted only from a command-line session the administrator logged in to with a private key
- `src/apps/sys_test/`: the built-in script host app example (AppService login, packaging, bundled dependencies)
- `test/app_installer_test/pikg_samples/script-host/`: a minimal Python script host app sample
- `../buckyos-websdk/src/runtime.ts`: the SDK's AppService runtime (identity environment variables, service addresses, token checks)
- `../buckyos-websdk/cli/modules/pikg.ts`: the `buckyos pikg` command (`--kind script`)
- `../buckyos-websdk/cli/modules/app.ts`: the `buckyos app` command (fetch, install, status, restart, rollback, uninstall and others)

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [Rust App Loader](../design/app_service/rust_app_loader.md)
- [PIKG package types](../design/pikg/types.md)
- [App package configuration](../design/sdk/app-package-config.md)
- [App development quick start](../design/sdk/app-dev-quickstart.md)
