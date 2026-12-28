<!-- source: doc/zh_CN/flow-krpc.md blob: fe2bbcacd182bd67454e527b92a00d03ade8cd6d -->
# Kernel flow: kRPC end to end

Almost every call between services in BuckyOS uses kRPC: the Desktop in the browser calls Control Panel, an app in a container calls MessageHub, a system service reads and writes system-config. This article follows one real call from start to finish: how the caller gets a session token, how the request finds a service instance through NodeGateway, what the message looks like, how the server verifies the token and runs the RBAC check, and what comes back on success and on failure. It is written for developers who write system services or who need to find out "why a call failed". After reading it you should be able to read a kRPC message, and know whether to look at the token, the gateway or the server-side authorization when a call fails.

## What kRPC is

kRPC is RPC as JSON over HTTP: the caller sends an HTTP POST to `/kapi/<service_name>`, and the request body is a JSON object holding the method name, the parameters and a metadata tuple called `sys`. It has three conventions:

- Services live under `/kapi/<service_name>`. The caller does not need to know which node or port a service is on; NodeGateway (the local gateway on each node, with its entry point at `127.0.0.1:3180`) finds it.
- The caller's identity is carried by the session token in the request body. Session tokens are issued by verify-hub (the service for unified login and token issuance). Services verify them themselves; the gateway does not.
- Authorization happens on the server: the service looks up the RBAC (Role-Based Access Control) policy by "who (user), through which app, on what resource, does what action". For the full permission model see [Permissions and privacy](permission-and-privacy.md); this article only shows at which step of a call it comes in.

```mermaid
sequenceDiagram
    participant C as Caller
    participant VH as verify-hub
    participant GW as NodeGateway
    participant S as Target service
    C->>VH: Exchange credentials for a session token
    VH-->>C: session token + refresh token
    C->>GW: POST /kapi/<service>, token in sys
    GW->>S: Pick an instance from SERVICE_INFO and forward
    S->>S: Verify signature and claims, RBAC check
    S-->>C: {"result": ...} or {"error": ...}
```

The rest of the article uses one concrete example for the whole process: the taskbar of the Desktop (the BuckyOS desktop in the browser) periodically calls the `system.metrics` method of the Control Panel service `control-panel` to read metrics such as CPU and memory.

## Step 1: get a session token

A session token is a JWT (JSON Web Token) that verify-hub signs with its own private key. It is valid for 15 minutes. The refresh token issued with it is valid for 7 days and is used to get new session tokens. A sudo session lasts only 3 minutes by default. The main claims in a token are `sub` (the subject, usually the user name), the target (`target_kind` plus fields such as `appid`, saying which app instance or system service the token is for; called "target" below), `token_use` (session or refresh), `exp`, `iss`, and the `sudo` flag. For the full list see [Permissions and privacy](permission-and-privacy.md). Different callers get their first token in different ways.

### WebUI in the browser

The user enters a password on the login page, and the login page calls Control Panel's `auth.login`. Control Panel logs in to verify-hub with the password, then, through `/sso_callback` on the domain of the target page, writes two cookies: the session token `buckyos_session_token` (read by the gateway when it checks the login state for an app page) and the HttpOnly refresh token `buckyos_refresh_token`. After that, whenever the SDK on the page (buckyos-websdk) needs a session token, it sends a POST to `/sso_refresh` (with the cookies). Control Panel exchanges the refresh token for a new pair, updates the cookies and returns the session token in the response; the SDK keeps it only in memory. Scripts on the page cannot read the refresh token.

### App services in containers

When node-daemon (the converging process on each node) starts an app container, it signs a login assertion (LoginAssertion) with the device's private key and puts it in the environment variable `BUCKYOS_APP_TOKEN`. Before its first access to system-config, the buckyos-api runtime in the app uses this assertion to call `login_by_jwt` on verify-hub and gets back a session token and a refresh token.

### System services

Kernel services and frame services are also started by node-daemon. Their assertion is in `<SERVICE_NAME_IN_UPPER_CASE>_SESSION_TOKEN` (for example `CONTROL_PANEL_SESSION_TOKEN`, with `-` replaced by `_`). At login the runtime checks that the `appid` in the assertion matches its own, and at the first renewal it also uses `login_by_jwt` to exchange it for a verify-hub token.

### Renewal

The buckyos-api runtime checks the session every 5 seconds. It exchanges the refresh token for a new pair when about a third of the session token’s lifetime remains. For a 15-minute token, the `jti` staggers refreshes across services that start together, leaving 5 to 7.5 minutes. Each request can take up to 10 seconds. After a timeout or connection failure the runtime keeps the current token and retries with backoff. It treats renewal as failed only if it still has no new token with 30 seconds left. If the refresh token has expired and the process can sign in with the device private key, it signs a new assertion and signs in again. If the session token has already expired when a call starts, for example after the machine wakes, the runtime tries to renew it once before sending the call. In the browser, the SDK calls `/sso_refresh` when needed.

## Step 2: find the service

The URL a caller uses depends on where it runs:

| Caller | URL |
| --- | --- |
| WebUI in the browser | The relative path `/kapi/<service>/`, sent to the Zone domain of the current page; it goes through ZoneGateway (the Zone's external entry point) first, then into NodeGateway on this node |
| System service (Rust) | If the target service has a started instance on this node, it connects to that instance's port directly; otherwise `http://127.0.0.1:3180/kapi/<service>`. system-config on the OOD is reached directly on `3200` |
| App service in a container | Usually port `3180` on the host gateway address (`BUCKYOS_HOST_GATEWAY`), with the same path; the Rust runtime also connects directly when there is an instance on this node |

For the full rules for each runtime form, see the "Call paths" section of [BuckyOS Runtime](../sdk/runtime.md). In the example, the Desktop's `callControlPanel` gets a client through `buckyos.getServiceRpcClient('control-panel')`, and the request goes to `/kapi/control-panel/`.

NodeGateway is the local cyfs-gateway. Its forwarding rules are in `boot_gateway.yaml`, and its data comes from `node_gateway_info.json`, generated by the scheduler:

1. It takes the service name from the path `/kapi/<service_id>` and looks up the service's selector in `SERVICE_INFO` (which nodes have instances, with ports and weights). If nothing is found, it returns HTTP 503 right away, with the response body `service_not_ready:<service_id>`.
2. The gateway does not parse the token at this step. The rules have a reserved list `block_services` for blocking services per app; the list the scheduler generates is currently always empty.
3. If there is an instance on this node, the request is forwarded to `127.0.0.1:<port>` with the path unchanged.
4. If the instance is on another node, the gateway takes the routes to that node from `ROUTES`, split into primary and backup routes. A route can be direct, relayed by an SN (Super Node, an assisting node on the public network), or forwarded through ZoneGateway; all of them use rtcp, a tunnel protocol authenticated by the device's DID (decentralized identifier). The gateway forwards round robin and moves to the next route on error or timeout, with at most 3 attempts. If `ROUTES` is missing, it falls back to the old `NODE_ROUTE_MAP`.

`control-panel` listens on port `4020`, and the scheduler only places it on the OOD (Owner Online Device, the node that hosts the core services) or on Server-type nodes. In a Zone with a single OOD, the request reaches `127.0.0.1:4020` at step 3. How routes are computed is described in [Kernel: cyfs-gateway](kernel-gateway.md).

`/kapi/kevent/*` is an exception: it does not look up `SERVICE_INFO` but goes straight to the kevent service inside the local node-daemon, and kevent does not require a token either. See [Kernel flow: kevent and kmsg](flow-kevent-kmsg.md).

## Step 3: the request message

The request body sent by the Desktop looks roughly like this:

```json
{
  "method": "system.metrics",
  "params": { "lite": true },
  "sys": [1733212345678, "<session token>"]
}
```

`sys` has four forms: `[seq]`, `[seq, token]`, `[seq, null, trace_id]` and `[seq, token, trace_id]`.

- `seq` is a sequence number the caller increments. The response must carry the same value back; if it does not match, the client reports `seq not match`.
- The second item is the session token. When only a trace id is passed, this position is `null`.
- `trace_id` is for tracing across services; the server returns it unchanged.

The server (`buckyos-http-server` in buckyos-base) accepts only POST, with a request body of at most 1 MiB. The default timeout of the Rust client is 15 seconds.

## Step 4: the server verifies the token

Services verify tokens themselves. At login, the buckyos-api runtime reads the Zone configuration and takes verify-hub's public key from its `verify_hub_info`. After that it does three things for each request:

1. Checks the signature and the expiry time.
2. Checks the claims: the issuer is verify-hub, the token is for a session (not a refresh token), and the target is valid. The `zone` in the token must be this Zone; a token issued by another Zone is not valid here.
3. Restricted sessions (sessions of Limited accounts and external users) are rejected by default; they are accepted only by methods the service explicitly opens to them.

Control Panel adds its own entry logic on top of this:

- It takes the token from `sys` first, and from the `session_token` parameter if there is none.
- Public methods such as `auth.login` do not require a token.
- For the other methods, after verifying the token it builds a caller principal: a regular user, a device, an Agent or an external DID. When the principal calls as an Agent in read-only mode, it can only call a set of read-only methods; `system.metrics` is one of them.

`system.metrics` only reads the metrics snapshot in Control Panel's memory, so it can run at this point.

## Step 5: the RBAC check

Methods that read or write Zone data must also pass RBAC. The service calls `runtime.enforce(req, action, resource)`: it checks once with the token's `sub` (the user) and once with the target (written as `app:<appid>` or `system:<service>`), and the call passes only if both allow it. With a sudo token, if the user side is not enough, it checks again as `su_<user name>`. When the result is a denial, the runtime rereads the policy once, bypassing the cache, and checks again, so that a grant that was just written is not denied. Where the policy comes from, what roles there are and how soon changes take effect are covered in the "Authorization: RBAC" section of [Permissions and privacy](permission-and-privacy.md).

`system.metrics` in the example does not need RBAC, but other Control Panel methods often read system-config. In that case system-config runs the same check on the resource `obj://config/<key>`; see [Kernel: system-config](kernel-system-config.md).

## Responses and errors

On success:

```json
{ "result": { "cpu": { "usagePercent": 12.5, "...": "..." }, "memory": { "...": "..." } }, "sys": [1733212345678] }
```

When the server's handler returns an error, the HTTP status is still 200 and the error is in the response body:

```json
{ "error": "Invalid token: missing session token", "sys": [7, "doc-trace-1"] }
```

The response above is what actually came back from calling `system.metrics` without a token on a development Zone (the request carried the trace id `doc-trace-1`). Typed errors also carry the two fields `code` and `data`; clients branch on `code` and do not parse the `error` text. For example, when access is denied, `code` is `access_denied` and `data` states the reason for the denial.

So, to find at which step a call failed:

- HTTP 503 `service_not_ready:<id>`: the gateway has no instance information for this service; check the scheduler and the service status.
- HTTP 200 with an `error` in the response body: the request reached the service; see whether the error is about the token (`Invalid token`, `Token expired`) or about permissions (`No permission`, `access_denied`).
- Timeout or connection error: check the routes; see [Kernel: cyfs-gateway](kernel-gateway.md).

## Cross-Zone calls

When calling a service in another Zone, a token from this Zone is not valid there. The flow differs in three places:

- **Where the token comes from**: this node uses the device private key to sign a cross-Zone login assertion (valid for at most 60 seconds) on behalf of a user or Agent DID it hosts, and sends it to `login_by_cross_zone_assertion` on the target Zone's verify-hub, which returns a token pair issued by the target Zone. The client caches them per (Zone, service, principal).
- **Transport**: it first tries the local gateway's SOCKS entry point `127.0.0.1:3186` and reaches the other side over rtcp; when rtcp cannot connect, it uses HTTPS to `https://<zone host>` instead and retries rtcp every 5 minutes.
- **Authorization**. The target Zone issues restricted External sessions for `msg-center`, `homestation` and `aiworkspace`. The principal is an external DID and can only call methods the target service explicitly opens. For `aiworkspace`, the session can only list workspaces that DID has joined. For `aicc`, the target Zone issues an account session only to a DID already bound to that account in the Zone.

The implementation is `CrossZoneClient` in `buckyos-api`. For the rules of cross-Zone login, see the "Cross-Zone" section of [Permissions and privacy](permission-and-privacy.md).

## Implementation

- buckyos-base `src/kRPC/src/protocol.rs`: encoding and decoding of requests, responses, the `sys` tuple and `RPCErrorDetail`
- buckyos-base `src/kRPC/src/lib.rs`: `RPCErrors`, the Rust client and its default timeout
- buckyos-base `src/kRPC/src/session_token.rs`: session token structure
- buckyos-base `src/buckyos-http-server/src/lib.rs`: kRPC server entry point (POST only, 1 MiB limit)
- buckyos-base `src/rbac/src/lib.rs`: casbin wrapper and `enforce`
- `src/kernel/buckyos-api/src/runtime.rs`: service URLs, login, keepalive and renewal, token verification, `enforce`
- `src/kernel/buckyos-api/src/app_availability.rs`, `app_identity.rs`: token claims and target
- `src/kernel/buckyos-api/src/lib.rs`: token environment variable names
- `src/kernel/buckyos-api/src/verify_hub_client.rs`: verify-hub client, refresh token lifetime
- `src/kernel/buckyos-api/src/rbac_config.rs`: default RBAC policy and `system/rbac/policy`
- `src/kernel/buckyos-api/src/hybrid_sso.rs`: `AccessDenial` and the `access_denied` error code
- `src/kernel/buckyos-api/src/cross_zone_client.rs`, `cross_zone_auth.rs`: cross-Zone login and transport
- `src/kernel/verify_hub/src/main.rs`: token issuance and lifetimes, cross-Zone assertion login
- `src/kernel/node_daemon/src/kernel_mgr.rs`, `app_loader.rs`: startup assertions for services and apps
- `src/kernel/sys_config_service/src/main.rs`: system-config authorization on `obj://config/<key>`
- `src/kernel/scheduler/src/system_config_agent.rs`: generates `node_gateway_info.json` (`SERVICE_INFO`, `ROUTES`)
- `src/kernel/scheduler/src/zone_route_builder.rs`: primary and backup route computation
- `src/kernel/scheduler/src/system_config_builder.rs`: specs and ports of services such as `control-panel`
- `src/rootfs/etc/boot_gateway.yaml`: NodeGateway forwarding rules
- `src/frame/control_panel/src/main.rs`: Control Panel's RPC entry point, method dispatch, and the methods a read-only Agent may call
- `src/frame/control_panel/src/sys_auth_backend.rs`: token extraction, per-method authentication, login and SSO cookies
- `src/frame/control_panel/src/dashboard.rs`: `system.metrics`
- `@buckyos/desktop-shared/controlPanel/call`, `controlPanel/systemMetrics` (buckyos-client-libs): calls on the Desktop side
- buckyos-websdk `src/krpc_client.ts`, `src/runtime.ts`: browser-side client, service URLs and `/sso_refresh`

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [buckyos-api-runtime: service discovery, login, choosing the call path](../design/arch/08_api_runtime.md)
- [BuckyOS API Runtime login mechanism](../design/sdk/runtime-login.md)
- [BuckyOS Service Selector](<../design/arch/gateway/service selector.md>)
- [Chapter 2: key concepts through a typical access flow](<../design/sdk/introduce/Chapter2 Acess app.md>)
