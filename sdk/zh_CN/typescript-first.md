# 优先使用 TypeScript 进行开发

BuckyOS 的应用可以用多种语言开发：Docker 应用里放什么语言的程序都行，系统服务大多是 Rust 写的。但对第三方开发者，我们推荐优先用 TypeScript。这篇文章说明原因，再给出从安装 SDK 到登录、调用系统服务的最小示例，最后说明浏览器和服务端的差别，以及什么时候该用 Rust。读完你可以在网页和脚本应用里用 SDK 调用 Zone 的系统服务。

## 为什么是 TypeScript

### SDK 和命令行是同一份源码

npm 包 `buckyos` 同时包含 SDK 和 `buckyos` 命令行工具。命令行的各个模块（buckyos-websdk 的 `cli/modules/`）就是用这个 SDK 写的，从 `buckyos/node` 导入。系统安装后自带的 `$BUCKYOS_ROOT/bin/buckyos`（`$BUCKYOS_ROOT` 是运行时目录，默认 `/opt/buckyos/`）运行的也是这份源码，由系统自带的 Deno 执行；在项目里用 `npx buckyos` 时则由 Node.js 执行。

这带来两个好处：

- 命令行能做的事，你的代码通过 SDK 都能做到，没有只给命令行用的内部接口。
- 命令行的源码就是现成的示例。想知道某个操作怎么调用，可以读对应模块的源码，或者用 `buckyos command describe <模块> <命令>` 看它的完整 JSON schema。

### 同一份代码跑在浏览器、Deno 和 Node.js

SDK 按运行环境分别构建：在浏览器里导入得到浏览器版，在 Node.js 和 Deno 里得到服务端版。初始化时，SDK 自己判断当前处于哪种运行环境，选择登录方式和系统服务的地址（见后文“运行环境”）。

BuckyOS 里需要运行 TypeScript 的地方都已经有运行时：

- 网页，包括静态网页应用和 AiWorkspace 的 HTML 控件，运行在浏览器里。
- 脚本应用由 Deno 运行：节点有容器运行时的，在系统的 Worker 镜像里运行；节点没有容器运行时的，用节点自带的 Deno 直接运行，这时只支持 TypeScript 和 JavaScript。
- 命令行和 Agent 工具由 Deno 运行。

所以用 TypeScript 写的应用，在没有容器运行时的 BuckyOS 版本上也能运行，不需要额外准备运行环境。

### Agent 能读懂，也能在此基础上派生

BuckyOS 给 Agent 写的工具，原则上也用 TypeScript 基于这个 SDK 编写，并且以源码形式随系统分发：

- `$BUCKYOS_ROOT/libexec/buckyos-tool/` 里是命令行的 TypeScript 源码和 SDK 的构建产物，后者带类型声明和含源码的 source map。Agent 的容器以只读方式挂载这些文件。
- `$BUCKYOS_ROOT/libexec/buckyos-agent/` 里是 Agent 专用的工具，例如图片生成、媒体处理，都是 Deno 运行的 TypeScript 源码。

Agent 读这些代码就能学会怎么调用系统，并在此基础上组合出新的工具。你的应用也用 TypeScript 和同一个 SDK 写，Agent 读你的代码、为你的应用写 skill 或工具时，面对的是同一套接口。

### xllm 有 TypeScript 运行时

xllm 是 BuckyOS 的 LLM 调用与上下文构造层。SDK 的 `buckyos/xllm` 是它的 TypeScript 实现：网页可以在自己的页面里运行一个带工具的 Agent 循环，工具就是页面里的 JavaScript 函数，模型调用经过 Zone 的 AICC（AI Compute Center，Zone 统一的 AI 调用入口），用的是当前用户的会话。TypeScript 版和 Rust 版用同样的运行记录格式，并用一组共享的测试向量保证行为一致；`buckyos/xllm/deno` 提供的 Deno 宿主可以接着运行 Rust 版留下的任务。

核心部分只用 `fetch`、`AbortController`、`TextEncoder` 这类 Web 标准 API，同一份代码可以在页面、Web Worker、Node.js 和 Deno 里运行。

## 开始

### 安装

```bash
npm install buckyos
```

当前版本是 0.7.x，要求 Node.js 22.13 或更高。SDK 更新较快，用 `package-lock.json` 等锁文件固定版本。不需要全局安装：`npx buckyos --help` 就能使用项目里的命令行。

在 Deno 里用 npm 说明符导入，例如在 `deno.json` 里写：

```json
{
  "imports": {
    "buckyos/node": "npm:buckyos@^0.7/node"
  }
}
```

脚本应用启动时不一定能联网，SDK 最好随包带上：把 SDK 的构建产物复制进包，导入映射指向包内的文件，做法见[脚本应用：依赖要随包带上](app-script-host.md#依赖要随包带上)。

### 导入路径

| 导入路径 | 用途 |
| --- | --- |
| `buckyos` | 按环境自动选择：浏览器里是浏览器版，Node.js 和 Deno 里是服务端版 |
| `buckyos/browser` | 明确使用浏览器版 |
| `buckyos/node` | 明确使用服务端版（Node.js、Deno） |
| `buckyos/xllm` | xllm 的 TypeScript 运行时 |
| `buckyos/xllm/deno` | xllm 的 Deno 宿主，不进浏览器包 |
| `buckyos/aiws_ext` | AiWorkspace 扩展控件的检查和打包 |
| `buckyos/app-frame` | 应用页面与承载它的宿主（Desktop 窗口、手机客户端）之间的消息，例如标题栏、系统对话框 |
| `buckyos/open-app` | 打开一个应用的请求，以及在新窗口打开还是切到已打开窗口的规则 |

其余导入路径（`buckyos/nfsp`、`buckyos/content`、`buckyos/transfer`、`buckyos/provision` 等）的说明见 SDK 仓库的 `doc/modules/`。

### 最小示例：网页

下面是一个静态网页应用的入口。它在未登录时跳到 Zone 的登录页，登录后读取当前用户和用户偏好：

```ts
import { buckyos } from 'buckyos/browser'

// 应用的 AppId：App DID did:bns:notes.alice 写成 notes.alice.bns.did
const APP_ID = 'notes.alice.bns.did'

async function start(): Promise<void> {
  await buckyos.initBuckyOS(APP_ID)

  const account = await buckyos.getAccountInfo()
  if (!account) {
    // 当前窗口跳到 Zone 的登录页；登录成功后跳回本页，页面重新加载
    await buckyos.loginByBrowserSSO()
    return
  }

  // 用户的主题、语言和公开资料，由 control-panel 服务提供
  const prefs = await buckyos.getUserPreferences()
  document.body.textContent = `${account.user_id} · ${prefs.locale ?? ''} · ${prefs.theme ?? ''}`
}

void start()
```

几点说明：

- `initBuckyOS` 的参数是应用的 AppId，必须和安装的应用一致。会话 cookie 按应用实例签发，网关和系统服务都按它判断“哪个应用、哪个用户”。
- 登录页在 `sys.<Zone 域名>/login`。应用不需要自己做登录界面，也接触不到用户的密码。
- 系统服务挂在 `/kapi/<服务名>` 下，和页面同源，浏览器里的调用不涉及跨域。

### 调用任意系统服务

SDK 为常用的系统服务提供了带类型的客户端，例如 `getAiccClient()`、`getAiWorkspaceClient()`、`getMsgCenterClient()`、`getTaskManagerClient()`、`getSystemConfigClient()`。没有专门客户端的方法，用通用的 kRPC 客户端调用：

```ts
import { buckyos } from 'buckyos/browser'

export async function readPreferences(): Promise<unknown> {
  const rpc = buckyos.getServiceRpcClient('control-panel')
  return await rpc.call('user.preferences.get', {})
}
```

kRPC 是系统服务之间的 RPC 协议：对 `/kapi/<服务名>` 发 HTTP POST，请求体是 JSON `{ "method": ..., "params": ..., "sys": [序号, 会话令牌] }`。SDK 负责填写序号和会话令牌；在服务端，SDK 还会定期向 verify-hub 续期会话。不用 SDK 的语言按这个格式直接发请求也可以。

### 最小示例：脚本应用的服务端

脚本应用的进程由 node-daemon 启动。下面的入口登录后提供一个 HTTP 服务：

```ts
import { buckyos, RuntimeType, VerifyHubClient } from 'buckyos/node'

// node-daemon 启动进程时注入身份环境变量。BUCKYOS_APP_TOKEN 是登录断言，
// 先用它向本节点网关上的 verify-hub 换出本应用实例的会话令牌和刷新令牌
const env = (name: string) => Deno.env.get(name) ?? ''
const gateway = env('BUCKYOS_HOST_GATEWAY') || 'host.docker.internal'
const verifyHub = new VerifyHubClient(new buckyos.kRPCClient(`http://${gateway}:3180/kapi/verify-hub`))
const tokens = await verifyHub.loginByJwt({
  jwt: env('BUCKYOS_APP_TOKEN'),
  target: { kind: 'app', app_instance_id: env('BUCKYOS_APP_INSTANCE_ID') },
})
await buckyos.initBuckyOS('', {
  appId: '', zoneHost: '', defaultProtocol: 'https://', // 身份从环境变量读取
  runtimeType: RuntimeType.AppService,
  sessionToken: tokens.session_token,
  refreshToken: tokens.refresh_token,
})
await buckyos.login() // 之后由 SDK 自动续期

const port = Number(env('BUCKYOS_SERVICE_PORT') || '3000')
Deno.serve({ port }, async () => {
  // 本应用实例的设置，存在 system-config 的 users/<所有者>/apps/<AppId>/settings
  const settingsKey = `users/${env('BUCKYOS_OWNER_USER_ID')}/apps/${buckyos.getAppId()}/settings`
  await buckyos.getSystemConfigClient().set(settingsKey, JSON.stringify({ last_visit: new Date().toISOString() }))
  return Response.json({
    app: buckyos.getAppInstanceId(), // <AppId>@<所有者>
    dataDir: buckyos.getAppDataDir(), // 本应用的持久数据目录，跨版本保留
    lastVisit: await buckyos.getAppSetting('last_visit'),
  })
})
```

几点说明：

- 当前版本的 SDK 以 `AppService` 初始化时，要传入已经换好的令牌。只调 `initBuckyOS()` 不传令牌时，SDK 会把 `BUCKYOS_APP_TOKEN` 当作会话令牌校验，报 `session token app_instance_id mismatch`。
- 设置还没写过时，`getAppSetting` 和 `setAppSetting` 都会因为读不到这个键而报错（`setAppSetting` 先读出现有设置再合并），所以例子用 system-config 客户端整体写入。
- 监听的端口以 `BUCKYOS_SERVICE_PORT` 为准，不要写死。打包和安装见[脚本应用](app-script-host.md)。

### 网页里运行 Agent 循环

`buckyos/xllm` 让页面用自己的工具运行一个 Agent 循环。下面的例子只给模型一个工具，模型调用经过 AICC：

```ts
import { AiccLlmClient, MemoryRunStore, XllmRun, XllmTask, createSiteRuntime } from 'buckyos/xllm'
import { buckyos } from 'buckyos/browser'

let note = ''

// 一个场景：模型只能调用这里列出的工具
const runtime = createSiteRuntime({
  scene: 'notes.append',
  origin: location.origin,
  hostname: location.hostname,
  tools: {
    append_note: {
      spec: {
        description: 'Append text to the note',
        args_schema: { type: 'object', properties: { text: { type: 'string' } }, required: ['text'] },
      },
      call: ({ text }) => {
        note += String(text)
        return 'ok'
      },
    },
  },
})

export async function askAgent(input: string): Promise<string> {
  const deps = {
    llm: new AiccLlmClient(buckyos.getAiccClient()), // 用当前登录用户的会话
    runtime,
    store: new MemoryRunStore(),
    hostPromptSections: 'NONE' as const,
  }
  const task = await XllmTask.prepareHosted(
    { model: 'llm.chat', max_tool_iterations: 4, tools: { enabled: true, tools: [{ name: 'append_note' }] } },
    'notes.append',
    'You help the user keep a note.',
    deps,
  )
  const run = await XllmRun.start(task, deps, { input })
  const outcome = await run.execute()
  return outcome.status
}
```

页面里的 Agent 能做的事，上限是页面自己的 JavaScript 能做的事：它用页面的会话，没有额外的权限。模型的输出不会被当作代码执行。

## 运行环境

SDK 在初始化时判断运行环境：浏览器页面是 `Browser`（在 BuckyOS APP 里是 `AppRuntime`）；Node.js 或 Deno 里，环境变量有 `BUCKYOS_APP_INSTANCE_ID` 时是 `AppService`（由 node-daemon 启动的应用进程），否则是 `AppClient`（命令行工具这类 Zone 外的客户端）。各环境的身份来源、系统服务地址和令牌续期见 [BuckyOS Runtime](runtime.md#运行形态)。

写代码时要注意的差别：

- 只在浏览器里有意义：`loginByBrowserSSO()` 跳转登录页；`getCurrentIdentity()`、`getUserPreferences()` 依赖登录页留下的浏览器会话，在服务端返回匿名身份或空结果。
- 只在 `AppService` 里有意义：`getAppDataDir()`，它返回 node-daemon 注入的 `BUCKYOS_DATA_DIR`。
- 应用的服务端不经过公网访问系统服务，而是访问所在节点的 NodeGateway：`http://<BUCKYOS_HOST_GATEWAY>:3180/kapi/<服务名>`。

`AppClient` 主要供命令行工具使用，第三方应用一般用不到它。

## 什么时候用 Rust

- 系统服务和内核组件用 Rust 写，使用本仓库的 `buckyos-api` crate（`src/kernel/buckyos-api/`）。它的运行时类型和 TypeScript SDK 对应（`AppClient`、`AppService`，以及系统服务用的 `KernelService` 等）。
- xllm 等运行时层保留 Rust 实现，TypeScript 版与它保持协议兼容。
- 第三方应用需要 Rust（或其他语言）时，打包成 Docker 镜像，见 [移植已有应用](app-port-existing.md)。容器里同样有 `BUCKYOS_APP_TOKEN` 等环境变量，程序可以按上面的 kRPC 格式直接调用系统服务。脚本应用只支持 TypeScript、JavaScript，以及容器模式下的 Python。

除此之外，优先用 TypeScript：它能运行在 BuckyOS 的所有形态上，SDK 最完整，Agent 也最容易读懂和复用。

## 对应实现

- buckyos-websdk `package.json`：npm 包名、版本、导出路径、Node.js 版本要求
- buckyos-websdk `src/sdk_core.ts`：`buckyos` 对象、登录方式的选择、应用设置、用户偏好
- buckyos-websdk `src/runtime.ts`：运行环境的判断、各环境的服务地址、会话令牌的校验和续期
- buckyos-websdk `src/krpc_client.ts`：kRPC 客户端
- buckyos-websdk `src/verify-hub-client.ts`：`VerifyHubClient`，`loginByJwt` 换令牌
- buckyos-websdk `src/browser.ts`、`src/node.ts`、`src/index.ts`：浏览器版和服务端版的入口
- buckyos-websdk `src/xllm/`：xllm 的 TypeScript 运行时；`tests/deno/`：Deno 宿主与 Rust 版的互操作测试
- buckyos-websdk `cli/`：`buckyos` 命令行，`cli/modules/` 是各命令模块，`cli/system_launcher.ts` 是系统安装版的启动入口
- `src/tools/buckyos-agent/`：Agent 专用的 TypeScript 工具
- `src/kernel/node_daemon/src/app_loader.rs`：注入应用进程的环境变量，向 Agent 容器挂载命令行和 SDK（`BUCKYOS_TOOL_MOUNT_ENTRIES`）
- `publish/aios/entrypoint.sh`：Worker 镜像里脚本应用的运行方式
- `src/kernel/buckyos-api/src/runtime.rs`：Rust 侧的运行时类型
- `src/frame/llm_context/tests/vectors/`：xllm 的 TypeScript 版和 Rust 版共用的测试向量
- `AGENTS.md` 的“工具实现原则”：Agent 工具优先用 TypeScript 编写

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [xllm TypeScript 运行时](../../design/llm_context/xllm_ts_runtime.md)
- [第三方应用开发：从 HTTP Server 到本地 DV 测试](../../design/sdk/app-dev-quickstart.md)
