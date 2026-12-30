# BuckyOS Runtime

BuckyOS Runtime 是每个进程自己的调用运行时：它负责“我是谁”“怎么登录”“要调用的系统服务在哪里”“我的配置在哪里”这几件事。应用代码拿到初始化好的 Runtime 之后，只管调用服务的接口。这篇写给第一次在 BuckyOS 上写代码的开发者，讲 Runtime 在不同运行形态下怎么初始化、身份和令牌从哪里来、调用走哪条路径，以及常用的接口。Rust 和 TypeScript 两套实现在几处行为不同，文中会逐一说明。

## Runtime 解决什么问题

在 BuckyOS 里调用一个系统服务，要先回答四个问题：

1. 身份：调用者是哪个应用、属于哪个用户。
2. 登录：拿什么凭据去 verify-hub（统一登录、签发会话令牌的服务）换会话令牌，令牌过期了怎么续。
3. 服务发现：服务跑在哪个节点、哪个端口，该直连、走本机网关，还是走 Zone 的公网入口。
4. 配置：Zone 的配置、本应用的设置存在哪里。

不同的运行形态对这四个问题的答案不同：浏览器里的页面只能靠 Cookie 登录，容器里的服务靠启动时注入的环境变量，Zone 外的命令行工具靠本地私钥。Runtime 把这些差别收在初始化里，应用代码面对的接口是一样的。

Runtime 有两份实现：

- Rust：`buckyos-api` crate 里的 `BuckyOSRuntime`，系统服务和 Rust 应用使用；
- TypeScript：npm 包 `buckyos`（也就是 SDK），入口有 `buckyos`、`buckyos/browser`、`buckyos/node`。网页应用和 Node.js、Deno 写的服务使用。

服务之间的调用协议是 kRPC，服务挂在 `/kapi/<服务名>` 下。一次 kRPC 调用从客户端到服务端经过哪些环节，见 [kRPC 端到端](../../doc/zh_CN/flow-krpc.md)。

## 运行形态

| 形态 | Rust 类型 | TypeScript 类型 | 身份来源 | 调用入口 |
| --- | --- | --- | --- | --- |
| 浏览器里的网页应用 | 无 | `Browser`（在 BuckyOS APP 内是 `AppRuntime`） | 应用域名下的登录 Cookie | 当前域名下的 `/kapi/<服务名>` |
| 容器里的应用服务 | `AppService` | `AppService` | node-daemon 注入的环境变量 | 本机 NodeGateway |
| 脚本应用 | `AppService` | `AppService` | 同上 | 本机 NodeGateway |
| Zone 外的客户端、命令行工具 | `AppClient` | `AppClient` | 会话令牌环境变量，或本地私钥签名 | Zone 的公网入口 |
| 系统服务 | `KernelService`、`FrameService`、`Kernel` | 无 | node-daemon 注入的服务令牌 | 本机实例或 NodeGateway |

几个名词：node-daemon 是每个节点上把本机收敛到目标状态的进程，应用和服务都由它启动；NodeGateway 是每个节点本地的网关，也就是本机的 cyfs-gateway，统一入口是 `127.0.0.1:3180`。

在 Node.js 里，TypeScript SDK 按环境自动判断类型：设置了 `BUCKYOS_APP_INSTANCE_ID` 就是 `AppService`，否则是 `AppClient`。在浏览器里是 `Browser`；页面运行在提供 `window.BuckyApi` 的 BuckyOS APP 里时是 `AppRuntime`，行为与 `Browser` 相同。

## 身份

每个应用有三个标识：

| 标识 | 例子 | 说明 |
| --- | --- | --- |
| App DID | `did:bns:hello-web.devtest` | 应用的去中心化身份，写在 `app.json` 的 `did` 里 |
| AppId | `hello-web.devtest.bns.did` | 由 App DID 推导，不含用户 |
| AppInstanceId | `hello-web.devtest.bns.did@devtest` | `<AppId>@<所有者用户>`，某个用户的一份应用 |

同一个应用被不同用户安装，就是不同的应用实例，数据、设置和登录会话都按实例隔离。SDK 的 `appIdFromDid()` 可以从 DID 算出 AppId。

## 登录与令牌

verify-hub 签发两种令牌：

- 会话令牌（session token）：15 分钟有效，调用服务时放在请求里。每个会话令牌绑定一个目标：某个应用实例，或者某个系统服务。
- 刷新令牌（refresh token）：7 天有效，用来换新的会话令牌。每次刷新都会换出一个新的刷新令牌，旧的在 35 秒宽限期后作废。

还有一种 sudo 会话：用户重新输入密码，verify-hub 签发一个带 `sudo` 标记的短时会话令牌，默认 3 分钟，最长 30 分钟，没有刷新令牌，Limited 账号不能申请。Zone 所有者忘了密码时，钱包用所有者私钥签一份一次性声明，经 `sudo_by_jwt` 换同样的 sudo 会话；这条路只给所有者账号，应用用不上。它表示“本人刚刚确认过”，本身不赋予管理员权限。目前要求 sudo 会话的操作有：在桌面（Control Panel）里安装、升级、回滚、卸载应用，这些操作还要求调用者是 Zone 管理员；修改密码；修改 Zone 域名；写入 `system/buckyos_dev_config`；在 Files 里访问“这台电脑”的宿主机文件、挂载本机目录。sudo 在 RBAC 里怎么生效，见[权限与隐私](../../doc/zh_CN/permission-and-privacy.md)。

登录时交给 verify-hub 的凭据因形态而异，登录之后的续期都由 Runtime 自动完成，应用代码不用处理。

### 浏览器

页面不保存任何密钥，靠网关在应用域名下设置的 Cookie：

```mermaid
sequenceDiagram
    participant P as 应用页面
    participant G as 网关（应用域名）
    participant L as 登录页（sys 子域名）
    P->>G: POST /sso_refresh（带 Cookie）
    G-->>P: 401，没有登录
    P->>L: buckyos.login() 跳转到 /login?redirect_url=...
    L-->>G: 登录成功，GET /sso_callback
    G-->>P: 设置 Cookie，回到原页面
    P->>G: POST /sso_refresh
    G-->>P: 会话令牌
```

`buckyos.initBuckyOS(appId)` 初始化时，SDK 从当前域名的 `/1.0/identifiers/self` 得到 Zone 的域名（缓存在 `localStorage` 的 `zone_host_name_v2`），再用 `POST /sso_refresh` 尝试取会话令牌。没有登录时，`getAccountInfo()` 返回 `null`，调用 `buckyos.login()` 跳到 `sys.<zone>/login`（沿用当前页面的 http 或 https），登录后浏览器经 `/sso_callback` 回到应用域名，网关在这里设置两个 Cookie：`buckyos_session_token`（会话令牌）和 `buckyos_refresh_token`（刷新令牌，HttpOnly，页面脚本读不到）。`buckyos.logout()` 请求 `/sso_logout` 并清掉本地缓存。

会话令牌绑定在应用实例上，所以只有页面从这个应用实例自己的域名打开时，登录和服务调用才能工作。

### 容器里的应用服务和脚本应用

node-daemon 启动应用时注入身份环境变量（见下文“环境变量协议”）。其中 `BUCKYOS_APP_TOKEN` 是本节点设备私钥签名的一次性登录断言（LoginAssertion）。Rust 和 TypeScript 的 `login()` 都能用它调用 verify-hub 的 `login_by_jwt`，换出绑定到本应用实例的会话令牌和刷新令牌。之后由 Runtime 自动续期。不要保存断言、转给别的进程或用它直接调用业务接口。

Runtime 初始化时会校验这些变量互相一致：`BUCKYOS_APP_INSTANCE_ID` 必须等于 `<BUCKYOS_APP_ID>@<BUCKYOS_OWNER_USER_ID>`，App DID 要能推出 AppId，`BUCKYOS_DATA_DIR` 必须是绝对路径；传入的 AppId 或所有者与环境变量不同时直接报错。所以在应用服务里初始化时，AppId 传空即可。

### Zone 外的客户端

`AppClient` 按顺序找凭据：

1. 环境变量 `BUCKYOS_APPCLIENT_SESSION_TOKEN`；
2. 本地的用户或设备私钥，自己签一个登录断言再去 verify-hub 换会话令牌。TypeScript SDK 在 `privateKeySearchPaths`、`BUCKYOS_APP_CLIENT_DIR`、`~/.buckyos`、`~/.buckycli`、`$BUCKYOS_ROOT`、`$BUCKYOS_ROOT/etc` 下查找私钥。

Zone 的域名来自 `BUCKYOS_ZONE_HOST`、节点的 `node_identity.json`，或用户配置里绑定的第一个 Zone。`buckyos` CLI 就是一个 `AppClient`，它的身份选择顺序见[搭建开发环境](dev-environment.md)。

### 系统服务

系统服务由 node-daemon 启动，令牌放在 `<服务名>_SESSION_TOKEN` 里，服务名转成大写、`-` 换成 `_`，例如 `verify-hub` 对应 `VERIFY_HUB_SESSION_TOKEN`。第三方应用用不到这一类。

## 调用路径

Runtime 按形态决定服务的 URL：

| 形态 | 实现 | URL |
| --- | --- | --- |
| 浏览器 | TypeScript | 相对路径 `/kapi/<服务名>/`，由当前域名的网关转发 |
| 应用服务 | TypeScript | `http://<BUCKYOS_HOST_GATEWAY>:3180/kapi/<服务名>`，变量缺失时用 `host.docker.internal` |
| 应用服务 | Rust | 服务在本节点有已启动的实例时直连它的端口；否则走 `http://<BUCKYOS_HOST_GATEWAY>:3180/kapi/<服务名>`。`nfs-server` 总是走 NodeGateway |
| 客户端 | TypeScript | 总是 `<defaultProtocol><zone 域名>/kapi/<服务名>` |
| 客户端 | Rust | 设置了 `BUCKYOS_HOST_GATEWAY` 时走该主机的 3180 端口；本机就是这个 Zone 的节点时走 `127.0.0.1:3180`；否则走 `http(s)://<zone 域名>/kapi/<服务名>` |
| 系统服务 | Rust | 本节点有实例时直连，否则走本机 NodeGateway；OOD 上的 `system_config` 直连 3200 端口 |

这样设计的原因是：容器里的进程访问不到宿主的 `127.0.0.1`，只能通过宿主网关地址（Docker 下是 `host.docker.internal`，Windows WSL containers 下是 `host.wslc.internal`）；跨节点的流量统一交给 NodeGateway，由它通过 rtcp（基于设备 DID 认证的隧道）转发，局域网里的明文流量也不直接发出去。

浏览器里的页面不需要知道服务在哪里：网关在每个应用域名下都接管了 `/kapi/*`，以及 `/1.0/identifiers/*`、`/.well-known/*`、`/sso_*`、`/ndn/*`、`/bucket/*`、`/home/*` 等系统路径，请求到了网关就会转给对应的系统服务。所以应用自己的页面和接口不要使用这些路径。

两份实现的差别：TypeScript 的 `AppClient` 没有 Rust 的“宿主网关”和“本机节点”两个分支，即使运行在 Zone 的节点上也走 Zone 的公网域名；TypeScript 的 `AppService` 总是经过 NodeGateway，不做本机直连。通常结果相同，只是多一跳转发。

## 配置

- Zone 配置：node-daemon 通过环境变量 `BUCKYOS_ZONE_CONFIG` 传给应用；Runtime 据此确定 Zone 的标识和信任入口。
- 应用设置：存在 system-config（Zone 的 KV 真相源）的 `users/<用户>/apps/<AppId>/settings` 下，是一个 JSON 对象。浏览器里 `<用户>` 是当前登录用户，应用服务里是实例的所有者。
  - Rust：`get_my_settings()` 读取整个对象，`update_my_settings(json_path, value)` 按 JSON 路径修改一部分。
  - TypeScript：`getAppSetting(name)` 读取一项，`setAppSetting(name, value)` 读出整个对象、改一项、整体写回。
  - 这个键在应用第一次写入之前不存在。这时 `getAppSetting()` 和 `setAppSetting()` 都会抛出 `system_config key not found`，因为 `setAppSetting()` 也要先读。所以第一次要用 `getSystemConfigClient().set(path, JSON.stringify(obj))` 写入整个对象，之后才能按项读写；读取失败时用默认值。
  - 应用只能读写自己的设置；读别的应用的设置会被拒绝（`No read permission`）。卸载应用时这个键不会被删除。
- 用户偏好：TypeScript 的 `getUserPreferences()` 返回用户选择的主题、强调色、语言和公开的个人资料，`onUserPreferencesChanged()` 订阅变化。

应用自己的大块数据不要放进设置，应当写进应用对象桶（bucket，应用保存对象的命名空间）或容器的数据目录，见[静态网页应用](app-static-web.md)和[移植已有应用](app-port-existing.md)。

## 环境变量协议

环境变量只用来把进程启动时必须知道的身份、路径和地址从 node-daemon 传给应用，不是持久化的配置。Docker 应用和脚本应用都会收到下面这些变量：

| 变量 | 内容 |
| --- | --- |
| `BUCKYOS_APP_ID` | AppId |
| `BUCKYOS_APP_DID` | App DID |
| `BUCKYOS_APP_INSTANCE_ID` | `<AppId>@<所有者>` |
| `BUCKYOS_OWNER_USER_ID` | 实例所有者的用户 ID |
| `BUCKYOS_DATA_DIR` | 持久数据目录，形如 `/opt/buckyos/data/home/<所有者>/.local/share/<AppId>` |
| `BUCKYOS_APP_TOKEN` | 设备签名的登录断言，用来换会话令牌 |
| `BUCKYOS_HOST_GATEWAY` | 从容器访问宿主网关用的主机名 |
| `BUCKYOS_KEVENT_DAEMON_ADDR` | kevent（内核事件通知）入口，`<宿主>:3183` |
| `BUCKYOS_ZONE_CONFIG` | Zone 配置 JSON |
| `BUCKYOS_THIS_DEVICE` | 本节点的设备文档 JSON |

另外还有 `app_instance_config`、`BUCKYOS_NODE_SESSION_ID`、`BUCKYOS_INSTANCE_EPOCH`，供 Runtime 和 node-daemon 内部使用，应用不应依赖。

脚本应用另外会收到 `BUCKYOS_SERVICE_PORT`（要监听的端口）、`BUCKYOS_APP_TYPE`、`BUCKYOS_PKG_DIR`、`BUCKYOS_LOG_DIR`、`BUCKYOS_STORAGE_DIR` 等变量，含义见[脚本应用](app-script-host.md)。自带 Docker 镜像的应用收不到这几个变量：程序监听 `app.json` 里声明的 `inner_port` 即可，见[移植已有应用](app-port-existing.md)。

客户端一侧可以设置的变量：`BUCKYOS_APPCLIENT_SESSION_TOKEN`（直接给出会话令牌）、`BUCKYOS_ZONE_HOST`（TypeScript 客户端的 Zone 域名）、`BUCKYOS_HOST_GATEWAY`（Rust 客户端的网关主机）。所有原生进程都认 `BUCKYOS_ROOT`，它是运行时目录，默认 `/opt/buckyos`，Windows 上是 `C:\buckyos`。

## 初始化与常用接口

### TypeScript：网页应用

```ts
import { buckyos } from 'buckyos'

await buckyos.initBuckyOS('hello-web.devtest.bns.did')
const account = await buckyos.getAccountInfo()
if (!account) {
  await buckyos.login()          // 跳转到登录页
} else {
  const settings = buckyos.getSystemConfigClient()
  const files = buckyos.getBucketClient()
}
```

完整的例子见[静态网页应用](app-static-web.md)。

### TypeScript：应用服务

```ts
import { buckyos } from 'buckyos/node'

await buckyos.initBuckyOS()      // 从环境变量读取并校验应用实例身份
await buckyos.login()            // 用登录断言换取会话，启动自动续期
const dataDir = buckyos.getAppDataDir()
```

这段代码需要随应用打包的 SDK 支持自动交换登录断言。已经通过 `VerifyHubClient.loginByJwt()` 换过令牌的应用仍可把 `sessionToken`、`refreshToken` 传给 `initBuckyOS` 的第二个参数，再调用 `login()` 启动续期。SDK 不会重复使用断言。手动交换的例子见 `src/apps/sys_test/main.ts` 的 `bootstrapSdk`。

### Rust

Rust 应用除了 `buckyos-api`，还要依赖 `kRPC` crate（在 `buckyos-base` 仓库里），错误类型 `RPCErrors` 来自它：

```rust
use buckyos_api::*;
use kRPC::RPCErrors;

async fn start() -> Result<(), RPCErrors> {
    let mut runtime = init_buckyos_api_runtime("", None, BuckyOSRuntimeType::AppService).await?;
    runtime.login().await?;                   // 用 BUCKYOS_APP_TOKEN 换会话令牌
    set_buckyos_api_runtime(runtime)?;        // 全进程只能调用一次
    let runtime = get_buckyos_api_runtime()?;
    let system_config = runtime.get_system_config_client().await?;
    let data_dir = std::env::var("BUCKYOS_DATA_DIR").unwrap_or_default();
    Ok(())
}
```

`set_buckyos_api_runtime()` 把 Runtime 注册成进程全局的，并启动后台续期任务；之后在任何地方用 `get_buckyos_api_runtime()` 取回。`login()` 失败时会按策略重试。数据目录直接读 `BUCKYOS_DATA_DIR`：Rust 的 `get_data_folder()` 对应用服务返回的是 `$BUCKYOS_ROOT/data/<用户>/<AppId>`，不是 node-daemon 挂载的那个目录。

使用 Runtime 上报实例心跳的 Rust 服务可以调用 `runtime.set_service_healthy(false)`，将后续心跳的 `health` 标为 `unhealthy`。服务恢复后调用 `runtime.set_service_healthy(true)`。默认值为 `healthy`，修改状态不会立即发送心跳。

### 常用接口

| 用途 | TypeScript | Rust |
| --- | --- | --- |
| 当前账号与会话令牌 | `getAccountInfo()`、`getCurrentIdentity()` | `get_session_token()` |
| system-config | `getSystemConfigClient()` | `get_system_config_client()` |
| 应用对象桶 | `getBucketClient()` | `get_bucket_client()` |
| 任务管理 | `getTaskManagerClient()` | `get_task_mgr_client()` |
| AI 调用（AICC） | `getAiccClient()` | `get_aicc_client()` |
| 消息中心 | `getMsgCenterClient()` | `get_msg_center_client()` |
| 事件 | `getKEventClient()`、`subscribeKEvent()` | `get_kevent_client()` |
| 工作流 | `getWorkflowClient()` | `get_workflow_service_client()` |
| 包仓库 | `getRepoClient()` | `get_repo_client()` |
| 校验别人的令牌 | `getVerifyHubClient().verifyToken()` | `get_verify_hub_client()` |
| 任意服务的 kRPC 客户端 | `getServiceRpcClient(name)` | `get_zone_service_krpc_client(name)` |
| 服务 URL | `getZoneServiceURL(name)` | `get_zone_service_url(name, https_only)` |

Rust 还有 `get_control_panel_client()`、`get_scheduler_client()`、`get_msg_queue_client()`、`get_opendan_client()`、`get_named_store()` 等，以及给系统服务做权限判断的 `enforce()`。`get_zone_service_krpc_client()` 返回的客户端带着当时的会话令牌快照，令牌会过期，每次调用前重新获取，不要长期保存。

### 回看任务进度

任务执行方调用 `report_progress` 时，可在 `progress` 顶层传入 `{"completed":1,"total":2}`。
两个值均须为非负安全整数，`total` 大于零且 `completed` 不超过 `total`。
满足条件时，TaskManager 只把这两个计数写入 `ProgressReported` 的 `payload.progress`，
随事件保留。其他格式或超出范围的进度仍可更新任务详情，但事件里没有这份计数。

客户端可调用 `getTaskManagerClient().listTaskEvents({ task_id })`，按 `task_revision`
回看各次上报。WebSDK 的 `taskEventProgressCounts(event)` 读取该事件的计数。
旧记录、只上报消息或只有元数据权限时返回 `null`。可以展示事件消息，不能用
`getTask()` 的最新值代替旧修订的进度。

按 `root_id` 查询整棵任务树时，每条事件按所属任务的当前权限返回。不可见任务的事件
会被跳过，因此空页也可能有 `next_cursor`。将它作为下一页的 `after_event_id`，直到不再返回游标。

## 对应实现

- `src/kernel/buckyos-api/src/runtime.rs`：Rust `BuckyOSRuntime`，运行形态、登录、续期、调用路径、设置
- `src/kernel/task_manager/src/server.rs`、`src/kernel/task_manager/src/acl.rs`、`../buckyos-websdk/src/task_mgr_client.ts`：任务进度事件、权限裁剪与查询
- `src/kernel/buckyos-api/src/lib.rs`：`init_buckyos_api_runtime`、`set_buckyos_api_runtime`、`get_buckyos_api_runtime`、服务令牌变量名
- `src/kernel/buckyos-api/src/app_schema.rs`：AppId、AppInstanceId
- `src/kernel/node_daemon/src/app_loader.rs`：给应用注入的环境变量和登录断言
- `src/kernel/verify_hub/src/main.rs`：令牌签发、刷新、sudo 会话
- `src/kernel/buckyos-api/src/verify_hub_client.rs`：令牌有效期常量、`login_by_jwt`
- `src/frame/control_panel/src/app_install_frontdoor.rs`：安装类操作对管理员和 sudo 的要求
- `src/frame/control_panel/src/user_mgr.rs`、`src/frame/control_panel/src/zone_domain.rs`：改密码、改 Zone 域名的 sudo 要求
- `src/frame/nfs_server/src/access.rs`：访问宿主机文件的 sudo 要求
- `src/kernel/sys_config_service/src/main.rs`：`system/buckyos_dev_config` 的 sudo 要求，应用设置的读写权限
- `src/rootfs/etc/boot_gateway.yaml`：网关接管的系统路径、`/sso_callback` 设置 Cookie、应用登录检查
- `../buckyos-websdk/src/runtime.ts`：TypeScript 各运行形态的初始化与调用路径
- `../buckyos-websdk/src/sdk_core.ts`：`initBuckyOS`、`login`、设置与客户端接口
- `../buckyos-websdk/src/browser.ts`、`../buckyos-websdk/src/node.ts`：浏览器与 Node.js 入口
- `../buckyos-websdk/src/auth_client.ts`：浏览器 SSO 跳转
- `../buckyos-websdk/src/verify-hub-client.ts`：`loginByJwt()`、`verifyToken()`
- `src/apps/sys_test/main.ts`：应用服务先换令牌再初始化 SDK 的实际用法
- `../buckyos-websdk/src/app_identity.ts`：从 DID 推导 AppId
- `../buckyos-websdk/src/user_preferences.ts`：用户偏好
- `../buckyos-websdk/examples/app_service_local_debug.ts`：应用服务初始化示例

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [buckyos api runtime](../../design/sdk/buckyos-api-runtime.md)
- [BuckyOS API Runtime 登录机制](../../design/sdk/runtime-login.md)
- [buckyos-api-runtime（服务发现 / 登录 / 调用路径选择）](../../design/arch/08_api_runtime.md)
- [环境变量协议](../../design/arch/11_env_contract.md)
