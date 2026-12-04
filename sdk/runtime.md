<!-- source: sdk/zh_CN/runtime.md blob: 8ffe5b325ab3f3279902d8b60e27fcad3dc36c11 -->
# BuckyOS Runtime

BuckyOS Runtime is each process's own calling runtime. It takes care of "who am I", "how do I sign in", "where is the system service I want to call" and "where is my configuration". Once app code has an initialized Runtime, it only needs to call service interfaces. This article is for developers who write code on BuckyOS for the first time. It covers how the Runtime is initialized in the different runtime forms, where identities and tokens come from, which path calls take, and the common interfaces. The Rust and TypeScript implementations behave differently in a few places; the article points these out one by one.

## What the Runtime solves

To call a system service in BuckyOS, four questions must be answered first:

1. Identity: which app the caller is, and which user it belongs to.
2. Login: which credentials to exchange at verify-hub (the service for unified login and session token issuance) for a session token, and how to renew the token when it expires.
3. Service discovery: which node and port the service runs on, and whether to connect directly, go through the local gateway, or go through the Zone's public entry.
4. Configuration: where the Zone's configuration and this app's settings are stored.

Different runtime forms answer these four questions differently: a page in the browser can only sign in through cookies, a service in a container relies on environment variables injected at startup, and a command-line tool outside the Zone relies on a local private key. The Runtime keeps these differences inside initialization, and app code faces the same interfaces.

There are two implementations of the Runtime:

- Rust: `BuckyOSRuntime` in the `buckyos-api` crate, used by system services and Rust apps;
- TypeScript: the npm package `buckyos` (that is, the SDK), with the entry points `buckyos`, `buckyos/browser` and `buckyos/node`. It is used by web apps and by services written for Node.js or Deno.

The call protocol between services is kRPC, and services are mounted under `/kapi/<service name>`. For the steps a kRPC call goes through from client to server, see [kRPC end to end](../doc/flow-krpc.md).

## Runtime forms

| Form | Rust type | TypeScript type | Identity source | Call entry |
| --- | --- | --- | --- | --- |
| Web app in the browser | None | `Browser` (`AppRuntime` inside the BuckyOS APP) | The login cookie under the app's domain | `/kapi/<service name>` under the current domain |
| App service in a container | `AppService` | `AppService` | Environment variables injected by node-daemon | The local NodeGateway |
| Script host app | `AppService` | `AppService` | Same as above | The local NodeGateway |
| Client or command-line tool outside the Zone | `AppClient` | `AppClient` | A session token environment variable, or a signature with a local private key | The Zone's public entry |
| System service | `KernelService`, `FrameService`, `Kernel` | None | The service token injected by node-daemon | The local instance or NodeGateway |

A few terms: node-daemon is the process on each node that converges the machine to its target state; apps and services are all started by it. NodeGateway is the local gateway on each node, that is, the local cyfs-gateway; its single entry is `127.0.0.1:3180`.

In Node.js, the TypeScript SDK decides the type from the environment: if `BUCKYOS_APP_INSTANCE_ID` is set, it is `AppService`; otherwise it is `AppClient`. In the browser it is `Browser`. When the page runs inside the BuckyOS APP, which provides `window.BuckyApi`, it is `AppRuntime`, which behaves the same as `Browser`.

## Identity

Each app has three identifiers:

| Identifier | Example | Description |
| --- | --- | --- |
| App DID | `did:bns:hello-web.devtest` | The app's decentralized identity, written in `did` in `app.json` |
| AppId | `hello-web.devtest.bns.did` | Derived from the App DID; contains no user |
| AppInstanceId | `hello-web.devtest.bns.did@devtest` | `<AppId>@<owner user>`, one user's copy of the app |

The same app installed by different users makes different app instances. Data, settings and login sessions are all isolated per instance. The SDK's `appIdFromDid()` computes the AppId from the DID.

## Login and tokens

verify-hub issues two kinds of tokens:

- Session token: valid for 15 minutes, carried in requests when calling services. Each session token is bound to one target: an app instance, or a system service.
- Refresh token: valid for 7 days, used to get new session tokens. Each refresh issues a new refresh token, and the old one becomes invalid after a 35-second grace period.

There is also the sudo session: the user enters the password again, and verify-hub issues a short-lived session token with a `sudo` mark, valid for 3 minutes by default and at most 30 minutes, with no refresh token. Limited accounts cannot request one. It means "the person has just confirmed"; by itself it grants no administrator rights. The operations that currently require a sudo session are: installing, upgrading, rolling back and uninstalling apps in Desktop (Control Panel), which also require the caller to be a Zone administrator; changing the password; changing the Zone domain; writing `system/buckyos_dev_config`; and, in Files, accessing the host's files under "this computer" and mounting local directories. For how sudo takes effect in RBAC, see [Permissions and privacy](../doc/permission-and-privacy.md).

The credentials given to verify-hub at login differ by form. After login, renewal is handled automatically by the Runtime, and app code does not deal with it.

### Browser

The page stores no keys. It relies on the cookies that the gateway sets under the app's domain:

```mermaid
sequenceDiagram
    participant P as App page
    participant G as Gateway (app domain)
    participant L as Login page (sys subdomain)
    P->>G: POST /sso_refresh (with cookie)
    G-->>P: 401, not signed in
    P->>L: buckyos.login() redirects to /login?redirect_url=...
    L-->>G: Login succeeds, GET /sso_callback
    G-->>P: Sets cookies, back to the original page
    P->>G: POST /sso_refresh
    G-->>P: Session token
```

When `buckyos.initBuckyOS(appId)` initializes, the SDK gets the Zone's domain from `/1.0/identifiers/self` on the current domain (cached as `zone_host_name_v2` in `localStorage`), then tries to get a session token with `POST /sso_refresh`. When the user is not signed in, `getAccountInfo()` returns `null`. Calling `buckyos.login()` goes to `sys.<zone>/login` (keeping the current page's http or https). After login, the browser comes back to the app's domain through `/sso_callback`, where the gateway sets two cookies: `buckyos_session_token` (the session token) and `buckyos_refresh_token` (the refresh token, HttpOnly, so page scripts cannot read it). `buckyos.logout()` requests `/sso_logout` and clears the local cache.

The session token is bound to the app instance, so sign-in and service calls work only when the page is opened from this app instance's own domain.

### App services in containers and script host apps

When node-daemon starts an app, it injects identity environment variables (see "Environment variable protocol" below). Among them, `BUCKYOS_APP_TOKEN` is a login assertion (LoginAssertion) signed with this node's device private key. It carries only `appid`, `sub` (the owner), the issuing device and the expiry time. It is not a session token itself: it must first be exchanged at verify-hub's `login_by_jwt` for a session token and a refresh token bound to this app instance. Rust's `login()` does this automatically. With the TypeScript SDK, the app currently has to call `VerifyHubClient.loginByJwt()` itself to make the exchange, then pass the tokens to `initBuckyOS()`; see the example below. After the exchange, the Runtime renews them automatically. The assertion is valid only for the current app instance; do not save it or pass it to other processes.

At initialization, the Runtime checks that these variables are consistent with each other: `BUCKYOS_APP_INSTANCE_ID` must equal `<BUCKYOS_APP_ID>@<BUCKYOS_OWNER_USER_ID>`, the AppId must be derivable from the App DID, and `BUCKYOS_DATA_DIR` must be an absolute path. If the AppId or the owner passed in differs from the environment variables, it fails right away. So when initializing in an app service, just pass an empty AppId.

### Clients outside the Zone

`AppClient` looks for credentials in this order:

1. The environment variable `BUCKYOS_APPCLIENT_SESSION_TOKEN`;
2. A local user or device private key: it signs a login assertion itself and exchanges it at verify-hub for a session token. The TypeScript SDK looks for private keys in `privateKeySearchPaths`, `BUCKYOS_APP_CLIENT_DIR`, `~/.buckyos`, `~/.buckycli`, `$BUCKYOS_ROOT` and `$BUCKYOS_ROOT/etc`.

The Zone's domain comes from `BUCKYOS_ZONE_HOST`, from the node's `node_identity.json`, or from the first Zone bound in the user configuration. The `buckyos` CLI is an `AppClient`; for its identity selection order, see [Setting up the development environment](dev-environment.md).

### System services

System services are started by node-daemon, and their token is in `<service name>_SESSION_TOKEN`, with the service name in upper case and `-` replaced by `_`. For example, `verify-hub` corresponds to `VERIFY_HUB_SESSION_TOKEN`. Third-party apps do not use this kind.

## Call paths

The Runtime decides the service URL by form:

| Form | Implementation | URL |
| --- | --- | --- |
| Browser | TypeScript | The relative path `/kapi/<service name>/`, forwarded by the gateway of the current domain |
| App service | TypeScript | `http://<BUCKYOS_HOST_GATEWAY>:3180/kapi/<service name>`; `host.docker.internal` when the variable is missing |
| App service | Rust | When the service has a started instance on this node, connects directly to its port; otherwise goes through `http://<BUCKYOS_HOST_GATEWAY>:3180/kapi/<service name>`. `nfs-server` always goes through NodeGateway |
| Client | TypeScript | Always `<defaultProtocol><zone domain>/kapi/<service name>` |
| Client | Rust | When `BUCKYOS_HOST_GATEWAY` is set, goes to port 3180 of that host; when this machine is a node of the Zone, goes to `127.0.0.1:3180`; otherwise goes to `http(s)://<zone domain>/kapi/<service name>` |
| System service | Rust | Connects directly when this node has an instance, otherwise goes through the local NodeGateway; `system_config` on the OOD is reached directly on port 3200 |

The reason for this design: a process in a container cannot reach the host's `127.0.0.1`, and can only go through the host gateway address (`host.docker.internal` under Docker, `host.wslc.internal` under Windows WSL containers). Traffic across nodes is all handed to NodeGateway, which forwards it over rtcp (the tunnel authenticated by device DIDs), so plain-text traffic is not sent directly even on the local network.

A page in the browser does not need to know where services are. Under every app domain, the gateway takes over `/kapi/*`, as well as system paths such as `/1.0/identifiers/*`, `/.well-known/*`, `/sso_*`, `/ndn/*`, `/bucket/*` and `/home/*`; once a request reaches the gateway, it is forwarded to the corresponding system service. So an app's own pages and APIs must not use these paths.

Differences between the two implementations: the TypeScript `AppClient` does not have the two branches "host gateway" and "local node" of Rust, so it goes through the Zone's public domain even when it runs on a node of the Zone. The TypeScript `AppService` always goes through NodeGateway and never connects directly to a local instance. The result is usually the same, with one more forwarding hop.

## Configuration

- Zone configuration: node-daemon passes it to the app in the environment variable `BUCKYOS_ZONE_CONFIG`. The Runtime uses it to determine the Zone's identity and trust entry point.
- App settings: stored in system-config (the Zone's KV source of truth) under `users/<user>/apps/<AppId>/settings`, as a JSON object. In the browser, `<user>` is the currently signed-in user; in an app service, it is the instance's owner.
  - Rust: `get_my_settings()` reads the whole object; `update_my_settings(json_path, value)` changes part of it by JSON path.
  - TypeScript: `getAppSetting(name)` reads one item; `setAppSetting(name, value)` reads the whole object, changes one item and writes the whole object back.
  - This key does not exist until the app writes to it for the first time. Until then, both `getAppSetting()` and `setAppSetting()` throw `system_config key not found`, because `setAppSetting()` also reads first. So the first time, write the whole object with `getSystemConfigClient().set(path, JSON.stringify(obj))`; only after that can items be read and written one by one. When reading fails, use default values.
  - An app can only read and write its own settings; reading another app's settings is refused (`No read permission`). The key is not deleted when the app is uninstalled.
- User preferences: TypeScript's `getUserPreferences()` returns the theme, accent color and language the user chose, and the user's public profile; `onUserPreferencesChanged()` subscribes to changes.

Do not put an app's own large data in settings. Write it to the app's bucket (the namespace where an app stores objects) or to the container's data directory; see [Static web apps](app-static-web.md) and [Porting an existing app](app-port-existing.md).

## Environment variable protocol

Environment variables are only for passing from node-daemon to the app the identity, paths and addresses a process must know when it starts. They are not persistent configuration. Docker apps and script host apps both receive the following variables:

| Variable | Content |
| --- | --- |
| `BUCKYOS_APP_ID` | AppId |
| `BUCKYOS_APP_DID` | App DID |
| `BUCKYOS_APP_INSTANCE_ID` | `<AppId>@<owner>` |
| `BUCKYOS_OWNER_USER_ID` | User ID of the instance's owner |
| `BUCKYOS_DATA_DIR` | Persistent data directory, such as `/opt/buckyos/data/home/<owner>/.local/share/<AppId>` |
| `BUCKYOS_APP_TOKEN` | Device-signed login assertion, used to get a session token |
| `BUCKYOS_HOST_GATEWAY` | Hostname used to reach the host gateway from the container |
| `BUCKYOS_KEVENT_DAEMON_ADDR` | Entry of kevent (kernel event notification), `<host>:3183` |
| `BUCKYOS_ZONE_CONFIG` | Zone configuration JSON |
| `BUCKYOS_THIS_DEVICE` | Device document JSON of this node |

There are also `app_instance_config`, `BUCKYOS_NODE_SESSION_ID` and `BUCKYOS_INSTANCE_EPOCH`, for internal use by the Runtime and node-daemon. Apps should not depend on them.

Script host apps also receive `BUCKYOS_SERVICE_PORT` (the port to listen on), `BUCKYOS_APP_TYPE`, `BUCKYOS_PKG_DIR`, `BUCKYOS_LOG_DIR`, `BUCKYOS_STORAGE_DIR` and other variables; for their meaning, see [Script host apps](app-script-host.md). Apps that bring their own Docker image do not receive these variables: the program just listens on the `inner_port` declared in `app.json`; see [Porting an existing app](app-port-existing.md).

Variables that can be set on the client side: `BUCKYOS_APPCLIENT_SESSION_TOKEN` (gives a session token directly), `BUCKYOS_ZONE_HOST` (the Zone domain for the TypeScript client) and `BUCKYOS_HOST_GATEWAY` (the gateway host for the Rust client). All native processes recognize `BUCKYOS_ROOT`, the runtime directory: `/opt/buckyos` by default, and `C:\buckyos` on Windows.

## Initialization and common interfaces

### TypeScript: web apps

```ts
import { buckyos } from 'buckyos'

await buckyos.initBuckyOS('hello-web.devtest.bns.did')
const account = await buckyos.getAccountInfo()
if (!account) {
  await buckyos.login()          // redirects to the login page
} else {
  const settings = buckyos.getSystemConfigClient()
  const files = buckyos.getBucketClient()
}
```

For a complete example, see [Static web apps](app-static-web.md).

### TypeScript: app services

```ts
import { buckyos, RuntimeType, VerifyHubClient } from 'buckyos/node'

const env = process.env
const gateway = env.BUCKYOS_HOST_GATEWAY ?? 'host.docker.internal'

// Exchange the login assertion injected by node-daemon for this instance's session token and refresh token
const verifyHub = new VerifyHubClient(
  new buckyos.kRPCClient(`http://${gateway}:3180/kapi/verify-hub`),
)
const { session_token, refresh_token } = await verifyHub.loginByJwt({
  jwt: env.BUCKYOS_APP_TOKEN!,
  target: { kind: 'app', app_instance_id: env.BUCKYOS_APP_INSTANCE_ID! },
})

await buckyos.initBuckyOS('', {
  appId: '',                     // an app service takes its identity from environment variables
  runtimeType: RuntimeType.AppService,
  zoneHost: '',
  defaultProtocol: 'https://',
  sessionToken: session_token,
  refreshToken: refresh_token,
})
await buckyos.login()            // checks the token, then renews it automatically
const dataDir = buckyos.getAppDataDir()
```

If you call `initBuckyOS()` directly as `AppService` without exchanging the token first, the SDK checks the `BUCKYOS_APP_TOKEN` login assertion as if it were a session token during initialization. This fails with `session token app_instance_id mismatch`, and `login()` is never reached. The server-side examples in [Prefer TypeScript for development](typescript-first.md) and [Script host apps](app-script-host.md) are written the same way.

### Rust

Besides `buckyos-api`, a Rust app also depends on the `kRPC` crate (in the `buckyos-base` repository), which provides the error type `RPCErrors`:

```rust
use buckyos_api::*;
use kRPC::RPCErrors;

async fn start() -> Result<(), RPCErrors> {
    let mut runtime = init_buckyos_api_runtime("", None, BuckyOSRuntimeType::AppService).await?;
    runtime.login().await?;                   // exchange BUCKYOS_APP_TOKEN for a session token
    set_buckyos_api_runtime(runtime)?;        // may be called only once per process
    let runtime = get_buckyos_api_runtime()?;
    let system_config = runtime.get_system_config_client().await?;
    let data_dir = std::env::var("BUCKYOS_DATA_DIR").unwrap_or_default();
    Ok(())
}
```

`set_buckyos_api_runtime()` registers the Runtime as process-global and starts the background renewal task. After that, get it back anywhere with `get_buckyos_api_runtime()`. When `login()` fails, it retries according to its policy. Read the data directory directly from `BUCKYOS_DATA_DIR`: for an app service, Rust's `get_data_folder()` returns `$BUCKYOS_ROOT/data/<user>/<AppId>`, not the directory that node-daemon mounts.

### Common interfaces

| Purpose | TypeScript | Rust |
| --- | --- | --- |
| Current account and session token | `getAccountInfo()`, `getCurrentIdentity()` | `get_session_token()` |
| system-config | `getSystemConfigClient()` | `get_system_config_client()` |
| App bucket | `getBucketClient()` | `get_bucket_client()` |
| Task management | `getTaskManagerClient()` | `get_task_mgr_client()` |
| AI calls (AICC) | `getAiccClient()` | `get_aicc_client()` |
| Message center | `getMsgCenterClient()` | `get_msg_center_client()` |
| Events | `getKEventClient()`, `subscribeKEvent()` | `get_kevent_client()` |
| Workflow | `getWorkflowClient()` | `get_workflow_service_client()` |
| Package repository | `getRepoClient()` | `get_repo_client()` |
| Verifying someone else's token | `getVerifyHubClient().verifyToken()` | `get_verify_hub_client()` |
| kRPC client for any service | `getServiceRpcClient(name)` | `get_zone_service_krpc_client(name)` |
| Service URL | `getZoneServiceURL(name)` | `get_zone_service_url(name, https_only)` |

Rust also has `get_control_panel_client()`, `get_scheduler_client()`, `get_msg_queue_client()`, `get_opendan_client()`, `get_named_store()` and others, as well as `enforce()`, which system services use for permission decisions. The client returned by `get_zone_service_krpc_client()` carries a snapshot of the session token at the time it was created. Tokens expire, so get it again before each call and do not keep it for long.

## Implementation

- `src/kernel/buckyos-api/src/runtime.rs`: Rust `BuckyOSRuntime`: runtime forms, login, renewal, call paths, settings
- `src/kernel/buckyos-api/src/lib.rs`: `init_buckyos_api_runtime`, `set_buckyos_api_runtime`, `get_buckyos_api_runtime`, names of the service token variables
- `src/kernel/buckyos-api/src/app_schema.rs`: AppId, AppInstanceId
- `src/kernel/node_daemon/src/app_loader.rs`: environment variables and login assertion injected into apps
- `src/kernel/verify_hub/src/main.rs`: token issuance, refresh, sudo sessions
- `src/kernel/buckyos-api/src/verify_hub_client.rs`: token validity constants, `login_by_jwt`
- `src/frame/control_panel/src/app_install_frontdoor.rs`: administrator and sudo requirements of install operations
- `src/frame/control_panel/src/user_mgr.rs`, `src/frame/control_panel/src/zone_domain.rs`: sudo requirements for changing the password and the Zone domain
- `src/frame/nfs_server/src/access.rs`: sudo requirement for accessing host files
- `src/kernel/sys_config_service/src/main.rs`: sudo requirement for `system/buckyos_dev_config`, read and write permissions on app settings
- `src/rootfs/etc/boot_gateway.yaml`: system paths taken over by the gateway, cookies set at `/sso_callback`, app login checks
- `../buckyos-websdk/src/runtime.ts`: TypeScript initialization and call paths for each runtime form
- `../buckyos-websdk/src/sdk_core.ts`: `initBuckyOS`, `login`, settings and client interfaces
- `../buckyos-websdk/src/browser.ts`, `../buckyos-websdk/src/node.ts`: browser and Node.js entry points
- `../buckyos-websdk/src/auth_client.ts`: browser SSO redirects
- `../buckyos-websdk/src/verify-hub-client.ts`: `loginByJwt()`, `verifyToken()`
- `src/apps/sys_test/main.ts`: real use of an app service exchanging the token before initializing the SDK
- `../buckyos-websdk/src/app_identity.ts`: deriving the AppId from a DID
- `../buckyos-websdk/src/user_preferences.ts`: user preferences
- `../buckyos-websdk/examples/app_service_local_debug.ts`: example of initializing an app service

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [buckyos api runtime](../design/sdk/buckyos-api-runtime.md)
- [BuckyOS API Runtime login mechanism](../design/sdk/runtime-login.md)
- [buckyos-api-runtime (service discovery / login / choosing the call path)](../design/arch/08_api_runtime.md)
- [Environment variable protocol](../design/arch/11_env_contract.md)
