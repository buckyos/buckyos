# 内核流程：kRPC 端到端

BuckyOS 里几乎所有服务之间的调用都用 kRPC：浏览器里的 Desktop 调控制面板，容器里的应用调消息中心，系统服务读写 system-config。本文跟着一次真实的调用从头走到尾：调用方怎样拿到会话令牌，请求怎样经 NodeGateway 找到服务实例，报文长什么样，服务端怎样验证令牌、做 RBAC 鉴权，以及成功和失败时返回什么。读者是要写系统服务、或者要排查“调用为什么失败”的开发者；读完应能看懂一条 kRPC 报文，并知道一次失败该从令牌、网关、服务端鉴权中的哪一环查起。

## kRPC 是什么

kRPC 是 JSON over HTTP 的 RPC：调用方向 `/kapi/<service_name>` 发一个 HTTP POST，请求体是一个 JSON 对象，里面有方法名、参数和一个叫 `sys` 的元数据元组。它有三个约定：

- 服务挂在 `/kapi/<service_name>` 下，调用方不需要知道服务在哪个节点、哪个端口，统一交给 NodeGateway（每个节点本地的网关，入口是 `127.0.0.1:3180`）去找。
- 调用方的身份放在请求体里的会话令牌中。会话令牌由 verify-hub（统一登录和签发令牌的服务）签发，服务自己验证，网关不验证。
- 授权在服务端做：服务按“谁（用户）用哪个应用、对什么资源、做什么动作”查 RBAC（基于角色的访问控制，Role-Based Access Control）策略。权限模型的完整说明见[权限与隐私](permission-and-privacy.md)，本文只讲它在一次调用里出现在哪一步。

```mermaid
sequenceDiagram
    participant C as 调用方
    participant VH as verify-hub
    participant GW as NodeGateway
    participant S as 目标服务
    C->>VH: 用凭据换会话令牌
    VH-->>C: session token + refresh token
    C->>GW: POST /kapi/<service>，sys 里带令牌
    GW->>S: 按 SERVICE_INFO 选实例并转发
    S->>S: 验证签名与声明，RBAC 鉴权
    S-->>C: {"result": ...} 或 {"error": ...}
```

下文用一个具体例子串起整个过程：Desktop（浏览器里的 BuckyOS 桌面）的任务栏定时调用控制面板服务 `control-panel` 的 `system.metrics` 方法，读取 CPU、内存等指标。

## 第一步：拿到会话令牌

会话令牌是 verify-hub 用自己的私钥签发的 JWT（JSON Web Token），有效期 15 分钟；同时签发的刷新令牌（refresh token）有效期 7 天，用来换新的会话令牌。sudo 会话默认只有 3 分钟。令牌里的主要声明是 `sub`（主体，通常是用户名）、目标（`target_kind` 加上 `appid` 等字段，说明令牌是给哪个应用实例或系统服务用的，下文简称 target）、`token_use`（会话还是刷新）、`exp`、`iss`，以及 `sudo` 标志，完整列表见[权限与隐私](permission-and-privacy.md)。不同调用方拿到第一个令牌的方式不同。

### 浏览器里的 WebUI

用户在登录页输入密码，登录页调用控制面板的 `auth.login`。控制面板转去 verify-hub 用密码登录，再经目标页面所在域名上的 `/sso_callback` 写入两个 Cookie：会话令牌 `buckyos_session_token`（网关检查应用页面的登录态时读它）和 HttpOnly 的刷新令牌 `buckyos_refresh_token`。之后页面上的 SDK（buckyos-websdk）每次需要会话令牌时，向 `/sso_refresh` 发 POST（带上 Cookie），控制面板用刷新令牌换一对新令牌、更新 Cookie，并在响应里返回会话令牌，SDK 只把它保存在内存里。页面里的脚本读不到刷新令牌。

密码登录和 sudo 都要检查请求时间。请求时间与 verify-hub 的时间相差超过 8 小时时，页面会提示请求时间超前或落后。请求时间落后可能是请求延迟，可以先重新提交。若问题持续，请检查本机和运行 verify-hub 的节点是否都已同步系统时间。

### 容器里的应用服务

node-daemon（每个节点上的收敛进程）启动应用容器时，用本设备的私钥签一份登录断言（LoginAssertion），放在环境变量 `BUCKYOS_APP_TOKEN` 里。应用里的 buckyos-api 运行时在第一次访问 system-config 之前，先拿这份断言向 verify-hub 调用 `login_by_jwt`，换回会话令牌和刷新令牌。

### 系统服务

内核服务和框架服务也由 node-daemon 拉起，断言放在 `<服务名大写>_SESSION_TOKEN` 里（例如 `CONTROL_PANEL_SESSION_TOKEN`，`-` 换成 `_`）。运行时登录时检查断言里的 `appid` 和自己一致，第一次续期时同样用 `login_by_jwt` 换成 verify-hub 的令牌。

### 续期

buckyos-api 运行时每 5 秒做一次保活。会话令牌剩下约三分之一有效期时（15 分钟的令牌剩 5 到 7.5 分钟，具体时刻由令牌的 `jti` 决定，同时启动的服务因此错开），用刷新令牌换一对新令牌；单次请求最多等 10 秒。这时因超时或连不上而失败，不影响手里的令牌，只是退避后再试；令牌只剩 30 秒仍未换到，才算续期失败。把令牌借给工具命令前，运行时会先把剩余不足 10 分钟的令牌续期；verify-hub 暂时没有应答时，直接借出手里这枚。刷新令牌也失效、而进程又能用设备私钥登录时，重新签断言登录。应用没有设备私钥：verify-hub 没有应答时，它一直退避重试；被明确拒绝后，只能由 node-daemon 重新签断言启动。OpenDAN 这时会自己退出，等 node-daemon 重新核验授权并启动它。发出调用时会话令牌已经到期（例如机器刚从睡眠中醒来），运行时先续期一次再发。浏览器侧则由 SDK 在需要时再调 `/sso_refresh`。

## 第二步：找到服务

调用方用什么 URL，取决于它在哪里运行：

| 调用方 | URL |
| --- | --- |
| 浏览器里的 WebUI | 相对路径 `/kapi/<service>/`，发到当前页面所在的 Zone 域名，先经 ZoneGateway（Zone 对外的访问入口），再进本节点的 NodeGateway |
| 系统服务（Rust） | 目标服务在本节点有已启动的实例时，直接连它的端口；否则 `http://127.0.0.1:3180/kapi/<service>`。OOD 上的 system-config 直接连 `3200` |
| 容器里的应用服务 | 一般是宿主机网关地址（`BUCKYOS_HOST_GATEWAY`）的 `3180` 端口，路径相同；Rust 运行时在本节点有实例时也会直连 |

各种运行形态的完整规则见 [BuckyOS Runtime](../../sdk/zh_CN/runtime.md) 的“调用路径”一节。在例子里，Desktop 的 `callControlPanel` 通过 `buckyos.getServiceRpcClient('control-panel')` 拿到客户端，请求发往 `/kapi/control-panel/`。

NodeGateway 就是本机的 cyfs-gateway。它的转发规则在 `boot_gateway.yaml` 里，数据来自调度器生成的 `node_gateway_info.json`：

1. 从路径 `/kapi/<service_id>` 取出服务名，到 `SERVICE_INFO` 里找这个服务的 selector（哪些节点上有实例、端口和权重）。找不到就直接返回 HTTP 503，响应体是 `service_not_ready:<service_id>`。
2. 网关在这一步不解析令牌。规则里预留了按应用屏蔽服务的名单 `block_services`，调度器目前生成的名单总是空的。
3. 本节点有实例时，转发到 `127.0.0.1:<port>`，路径原样保留。
4. 实例在其它节点时，从 `ROUTES` 里取到达该节点的路线，分成主路线和备用路线。路线可能是直连，也可能经 SN（Super Node，公网上的协助节点）中继或经 ZoneGateway 转发，都走 rtcp：一种用设备的 DID（去中心化身份标识）认证的隧道协议。网关用 round robin 转发，出错或超时时换下一个，最多试 3 次。`ROUTES` 缺失时退回老的 `NODE_ROUTE_MAP`。

`control-panel` 监听 `4020` 端口，调度器只把它放在 OOD（Owner Online Device，承载核心服务的节点）或 Server 类节点上。只有一个 OOD 的 Zone 里，请求在第 3 步就到了 `127.0.0.1:4020`。路线怎样计算见[内核：cyfs-gateway](kernel-gateway.md)。

`/kapi/kevent/*` 是一个例外：它不查 `SERVICE_INFO`，直接转给本机 node-daemon 里的 kevent 服务，kevent 也不要求令牌，见[内核流程：kevent 与 kmsg](flow-kevent-kmsg.md)。

## 第三步：请求报文

Desktop 发出的请求体大致是：

```json
{
  "method": "system.metrics",
  "params": { "lite": true },
  "sys": [1733212345678, "<session token>"]
}
```

`sys` 有四种形态：`[seq]`、`[seq, token]`、`[seq, null, trace_id]`、`[seq, token, trace_id]`。

- `seq` 是调用方自增的序号，响应必须带回同一个值，客户端发现不一致会报 `seq not match`。
- 第二项是会话令牌。只传 trace id 时，这一位写 `null`。
- `trace_id` 用于跨服务追踪，服务端原样带回。

服务端（buckyos-base 的 `buckyos-http-server`）只接受 POST，请求体上限 1 MiB。Rust 客户端的默认超时是 15 秒。

## 第四步：服务端验证令牌

令牌由服务自己验证。buckyos-api 运行时登录时读取 Zone 配置，从其中的 `verify_hub_info` 拿到 verify-hub 的公钥，之后对每个请求做三件事：

1. 验签名和过期时间。
2. 检查声明：签发者是 verify-hub，令牌用途是会话（不是刷新令牌），target 合法；令牌带的 `zone` 必须是本 Zone，别的 Zone 签发的令牌在这里无效。
3. 受限会话（Limited 账号和外部用户的会话）默认被拒绝，只有服务显式开放给它们的方法才接受。

控制面板在此基础上还有自己的入口逻辑：

- 先从 `sys` 取令牌，没有时再看参数里的 `session_token`。
- `auth.login` 这类公开方法不要求令牌。
- 其余方法验证令牌后构造一个调用主体：普通用户、设备、Agent 或外部 DID。主体以 Agent 的身份、只读模式调用时，只能调一组只读方法，`system.metrics` 在其中。

`system.metrics` 只读取控制面板内存里的指标快照，所以到这一步就可以执行了。

## 第五步：RBAC 鉴权

要读写 Zone 数据的方法，还要过 RBAC。服务调用 `runtime.enforce(req, action, resource)`：用令牌的 `sub`（用户）和 target（写成 `app:<appid>` 或 `system:<service>`）各判断一次，两边都允许才通过；sudo 令牌在用户一侧不够时再按 `su_<用户名>` 判断。判定为拒绝时，运行时会绕过缓存重读一次策略再判断，避免刚写入的授权被拒。策略从哪里来、有哪些角色、多久生效，见[权限与隐私](permission-and-privacy.md)的“授权：RBAC”一节。

例子里的 `system.metrics` 不需要 RBAC，控制面板的其它方法常要读 system-config。这时 system-config 按资源 `obj://config/<key>` 做同样的判断，见[内核：system-config](kernel-system-config.md)。

## 响应与错误

成功时：

```json
{ "result": { "cpu": { "usagePercent": 12.5, "...": "..." }, "memory": { "...": "..." } }, "sys": [1733212345678] }
```

服务端的处理函数返回错误时，HTTP 状态仍是 200，错误放在响应体里：

```json
{ "error": "Invalid token: missing session token", "sys": [7, "doc-trace-1"] }
```

上面这条是在开发 Zone 上不带令牌调用 `system.metrics` 的实际返回（请求里带了 trace id `doc-trace-1`）。有类型的错误还会带 `code` 和 `data` 两个字段，客户端按 `code` 分支，不去解析 `error` 文本。例如访问被拒时 `code` 是 `access_denied`，`data` 里写明拒绝原因。

所以判断一次调用失败在哪一环：

- 收到 HTTP 503 `service_not_ready:<id>`：网关没有这个服务的实例信息，查调度器和服务状态；
- 收到 HTTP 200 但响应体有 `error`：请求到了服务，看错误是令牌（`Invalid token`、`Token expired`）还是权限（`No permission`、`access_denied`）；
- 超时或连接错误：查路线，见[内核：cyfs-gateway](kernel-gateway.md)。

## 跨 Zone 调用

调用另一个 Zone 的服务时，本 Zone 的令牌在对方那里无效，流程有三处不同：

- **令牌来源**：本节点用设备私钥，替自己托管的用户或 Agent DID 签一份跨 Zone 登录断言（有效期不超过 60 秒），发给目标 Zone verify-hub 的 `login_by_cross_zone_assertion`，换回目标 Zone 签发的令牌对。客户端按（Zone、服务、主体）分别缓存。
- **传输**优先走本机网关的 SOCKS 入口 `127.0.0.1:3186`。网关按[跨 Zone 直连规则](rtcp.md#跨-zone-直连)选择地址。没有直连候选或 rtcp 连不上时，客户端改用 HTTPS 访问 `https://<zone host>`。退避期满后的下一次请求仍走 HTTPS，同时在后台探测 rtcp。探测收到 HTTP 响应后，后续请求恢复优先使用 rtcp。
- **鉴权**。目标 Zone 为 `msg-center`、`homestation` 和 `aiworkspace` 签发受限的 External 会话。主体是外部 DID，只能调用目标服务明确开放的方法。对 `aiworkspace`，会话仅允许查询该 DID 加入的工作区。对 `aicc`，目标 Zone 只给已经绑定了本 Zone 账号的 DID 签发这个账号的会话。

实现在 `buckyos-api` 的 `CrossZoneClient`。跨 Zone 登录的规则见[权限与隐私](permission-and-privacy.md)的“跨 Zone”一节。

## 对应实现

- buckyos-base `src/kRPC/src/protocol.rs`：请求、响应、`sys` 元组与 `RPCErrorDetail` 的编解码
- buckyos-base `src/kRPC/src/lib.rs`：`RPCErrors`、Rust 客户端与默认超时
- buckyos-base `src/kRPC/src/session_token.rs`：会话令牌结构
- buckyos-base `src/buckyos-http-server/src/lib.rs`：kRPC 服务端入口（只收 POST、1 MiB 上限）
- buckyos-base `src/rbac/src/lib.rs`：casbin 封装与 `enforce`
- `src/kernel/buckyos-api/src/runtime.rs`：服务 URL、登录、保活与续期、令牌验证、`enforce`
- `src/kernel/buckyos-api/src/app_availability.rs`、`app_identity.rs`：令牌声明与 target
- `src/kernel/buckyos-api/src/lib.rs`：令牌环境变量名
- `src/kernel/buckyos-api/src/verify_hub_client.rs`：verify-hub 客户端，刷新令牌有效期
- `src/kernel/buckyos-api/src/rbac_config.rs`：默认 RBAC 策略与 `system/rbac/policy`
- `src/kernel/buckyos-api/src/hybrid_sso.rs`：`AccessDenial` 与 `access_denied` 错误码
- `src/kernel/buckyos-api/src/cross_zone_client.rs`、`cross_zone_auth.rs`：跨 Zone 登录与传输
- `src/kernel/verify_hub/src/main.rs`：令牌签发与有效期、跨 Zone 断言登录
- `src/kernel/node_daemon/src/kernel_mgr.rs`、`app_loader.rs`：为服务和应用签发启动断言
- `src/kernel/sys_config_service/src/main.rs`：system-config 对 `obj://config/<key>` 的鉴权
- `src/kernel/scheduler/src/system_config_agent.rs`：生成 `node_gateway_info.json`（`SERVICE_INFO`、`ROUTES`）
- `src/kernel/scheduler/src/zone_route_builder.rs`：主备路线计算
- `src/kernel/scheduler/src/system_config_builder.rs`：`control-panel` 等服务的规格与端口
- `src/rootfs/etc/boot_gateway.yaml`：NodeGateway 的转发规则
- `src/frame/control_panel/src/main.rs`：控制面板的 RPC 入口、方法分发与只读 Agent 可调的方法
- `src/frame/control_panel/src/sys_auth_backend.rs`：令牌提取、按方法认证、登录与 SSO Cookie
- `src/frame/control_panel/src/dashboard.rs`：`system.metrics`
- `@buckyos/desktop-shared/controlPanel/call`、`controlPanel/systemMetrics`（buckyos-client-libs）：Desktop 侧的调用
- buckyos-websdk `src/krpc_client.ts`、`src/runtime.ts`：浏览器侧客户端、服务 URL 与 `/sso_refresh`

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [buckyos-api-runtime：服务发现、登录、调用路径选择](../../design/arch/08_api_runtime.md)
- [BuckyOS API Runtime 登录机制](../../design/sdk/runtime-login.md)
- [BuckyOS Service Selector](<../../design/arch/gateway/service selector.md>)
- [第二章：通过典型的访问流程了解关键概念](<../../design/sdk/introduce/Chapter2 Acess app.md>)
