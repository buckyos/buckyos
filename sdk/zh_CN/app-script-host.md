# 脚本应用

脚本应用是由系统提供的脚本运行时执行的应用：你交付 TypeScript（或 Python）源码，系统负责准备运行环境、启动进程、在崩溃后拉起，不需要自己构建容器镜像。这篇写给要在 BuckyOS 上开发带后台逻辑的应用的开发者，读完你会知道：脚本应用由谁执行、跑在什么环境里、入口怎么确定、进程能看到和访问什么、生命周期和日志，以及从写代码到打包安装的完整步骤。

如果你的应用只有前端，看[静态网页应用](app-static-web.md)；如果已经有一个服务端程序或 Docker 镜像，看[移植已有应用](app-port-existing.md)。几种类型的对比见 [App 类型：应该开发哪一种](app-types.md)。

## 整体：一个脚本应用怎么跑起来

脚本应用是一种 `dapp`：它的 AppDoc（应用的元数据文档，带发布者签名）`categories` 里写 `dapp`，包里有一个名为 `script` 的子包，装的就是你的源码。

安装之后，应用在 Zone（用户拥有的一组设备）里成为某个用户的一份应用实例。调度器决定把实例放在哪个节点上、用什么方式运行；那个节点上的 node-daemon（每个节点上把本机拉到目标状态的收敛进程）里的应用加载器负责真正启动它。

```mermaid
flowchart LR
  A[".pikg 安装"] --> B["调度器：分配节点、端口、子域名"]
  B --> C["node-daemon 的应用加载器"]
  C -->|节点支持容器| D["容器模式：系统 Worker 镜像里运行"]
  C -->|节点不支持容器| E["原生模式：节点自带的 Deno 直接运行"]
```

两种运行方式由节点决定，开发者不需要也不能选：

| | 容器模式 | 原生模式 |
| --- | --- | --- |
| 什么时候 | 节点有容器运行时（通常情况） | 节点没有容器运行时，例如 BuckyOS Desktop Lite（产品版本 `lite`） |
| 执行者 | 系统的 Worker 镜像（`paios/aios`），每个应用实例一个容器 | 节点自带的 Deno：`$BUCKYOS_ROOT/libexec/buckyos-tool/runtime/deno` |
| 支持的语言 | TypeScript / JavaScript（Deno），Python | 只有 TypeScript / JavaScript（Deno） |
| 进程权限 | 容器内不限制（`deno run --allow-all`） | Deno 权限收紧到应用自己的目录（见下文） |
| 能运行哪些应用 | 任何安装成功的脚本应用 | 产品清单里预装的脚本应用；在 Lite 版上，还有用户自己的脚本应用 |

`$BUCKYOS_ROOT` 是运行时目录，默认 `/opt/buckyos/`。

原生模式的限制来自产品版本的准入规则：

- Lite 版只接受用户“自己的”脚本应用：AppDoc 的 `owner` 必须是为其安装的那个用户，包里只有一个 `script` 子包，入口是 Deno 能运行的文件（`.ts`、`.tsx`、`.mts`、`.cts`、`.js`、`.jsx`、`.mjs`、`.cjs`）。Python 入口会被拒绝。
- 不是 Lite 版的系统上，没有容器运行时的节点只运行产品清单里预装的脚本应用，其他脚本应用在这样的节点上会被拒绝启动。

所以要让应用在各种节点上都能跑，用 TypeScript 写，入口用 `.ts`。

## 包的结构

一个脚本应用的项目目录：

```
hello-script/
├── dapp_meta/
│   ├── app.json        应用元数据（生成 AppDoc）
│   └── pikg.json       打包配置：script 子包从哪个目录来
└── dist/               script 子包的内容，原样进包
    ├── main.ts         入口
    ├── deno.json       表明这是 TypeScript 应用，也放导入映射
    └── buckyos_script.json   可选：指明入口
```

`dapp_meta/` 可以用 `buckyos pikg init` 生成（见后文“从零到安装”），再手工补上服务端点。

### app.json

最小可用的 `app.json`：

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

要点：

- `service_endpoints` 声明应用对外提供的服务。`www` 是主服务；只有一个服务时，它就是主服务。
- `inner_port` 是应用在容器里监听的端口。实际监听哪个端口以环境变量 `BUCKYOS_SERVICE_PORT` 为准（见下文），不要写死。
- `expose.route.type: "web"` 表示经网关以子域名对外提供 HTTPS 访问：安装时给它分配一个子域名（`buckyos app status` 输出里的 `web_hosts`，通常就是应用名），用户用 `https://<子域名>.<Zone 域名>/` 访问。
- 端点的 `required` 和 `expose` 的 `scope`、`allow_guest` 即使取默认值也要写出来（`scope` 没有特别的范围时写空字符串）。省略了它们，打包能通过，安装却会在校验阶段以 `appdoc_binding` 检查失败。
- `allow_guest` 表示是否允许未登录的访客访问这个入口。为 `false` 时，网关把未登录的请求转到 Zone 的登录页。
- `permissions` 列出应用申请的系统权限，每项是 `{ "scope_path": ..., "required": ..., "exp": ... }`。权限模型见[权限与隐私](../../doc/zh_CN/permission-and-privacy.md)。

`service_config_tips` 里还可以申请应用对象桶（`buckets`）、存储配额（`storage_quota_mib`）等，参考 `src/apps/sys_test/dapp_meta/app.json`。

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

`sub_pkgs.script.source` 指向源码目录；打包时整个目录进 `script` 子包。

## 入口怎么确定

入口按下面的顺序找，两种模式相同：

1. 包根目录里 `buckyos_script.json` 的 `entry`，例如 `{"entry": "main.ts"}`。必须是包内的相对路径，并且文件存在。
2. 没有指明时按候选名找第一个存在的文件。TypeScript：`main.ts`、`start.ts`、`index.ts`、`main.tsx`、`start.tsx`、`index.tsx`；Python：`main.py`、`start.py`、`__main__.py`。有 `deno.json` 或 `deno.jsonc` 时只找 TypeScript 的；否则有 `pyproject.toml` 或 `requirements.txt` 时只找 Python 的；都没有时两组都找。

用什么运行入口，两种模式的判断方式不同：

- 原生模式按入口的扩展名：Deno 能运行的扩展名用节点的 Deno 运行，其他的（包括 `.py`）不运行。
- 容器模式按包里的文件判断语言，不看入口的扩展名：有 `deno.json` 或 `deno.jsonc` 是 TypeScript；否则有 `pyproject.toml` 或 `requirements.txt` 是 Python；否则看有没有 TypeScript 的候选文件，再看 Python 的。判断不出语言时启动失败，例如入口用 `buckyos_script.json` 指成 `server.ts`、包里又没有 `deno.json` 的情况。
  - TypeScript：有 `deno.json` 时先 `deno cache` 预取依赖，然后 `deno run --allow-all <入口>`。
  - Python：在实例卷里建一个虚拟环境（`/opt/buckyos/instance/venv`），`pyproject.toml` 或 `requirements.txt` 有变化时重新安装依赖，然后用这个环境的 `python` 运行入口。

所以 TypeScript 应用在包根放一个 `deno.json`（没有配置时写 `{}` 即可），入口不是候选名时再写 `buckyos_script.json`。

### 依赖要随包带上

启动时的网络不一定可用，原生模式的 Deno 缓存目录开始时也是空的。依赖最好在构建时放进包里：在 `deno.json` 里打开 `vendor`，构建时 `deno cache` 把 `jsr:`、`npm:` 依赖放进包内的 `vendor/` 目录。

BuckyOS 的 TypeScript SDK（npm 包 `buckyos`）可以把它的构建产物复制进包，再用导入映射指过去。例如把 SDK 的 `dist/` 复制到 `dist/vendor/buckyos/`，`deno.json` 写：

```json
{ "imports": { "buckyos/node": "./vendor/buckyos/node.mjs" } }
```

`src/apps/sys_test/` 是一个完整的例子：它的 `prepare.mjs` 只复制 SDK `dist/node.mjs` 实际用到的模块，`jsr:` 依赖 vendor 进包，断网、缓存为空时也能启动。

## 运行环境：进程看到什么

### 环境变量

身份、地址类的变量（`BUCKYOS_APP_ID`、`BUCKYOS_APP_DID`、`BUCKYOS_APP_INSTANCE_ID`、`BUCKYOS_OWNER_USER_ID`、`BUCKYOS_APP_TOKEN`、`BUCKYOS_DATA_DIR`、`BUCKYOS_HOST_GATEWAY`、`BUCKYOS_KEVENT_DAEMON_ADDR`、`BUCKYOS_ZONE_CONFIG`、`BUCKYOS_THIS_DEVICE`）和所有应用一样，含义见 [BuckyOS Runtime 的环境变量协议](runtime.md#环境变量协议)。脚本应用另外会收到：

| 变量 | 含义 |
| --- | --- |
| `BUCKYOS_SERVICE_PORT` | 主服务要监听的端口 |
| `BUCKYOS_APP_TYPE` | 脚本应用是 `script` |
| `BUCKYOS_PKG_DIR` | 入口所在的包目录 |
| `BUCKYOS_LOG_DIR` | 应用自己写日志文件的目录 |
| `BUCKYOS_STORAGE_DIR` | 这个实例自己的存储目录（见下文“目录”） |
| `SCRIPT_APP_ID`、`SCRIPT_PACKAGE_ROOT`、`SCRIPT_DATA_ROOT` | 应用标识、包目录、数据目录，供旧的脚本使用 |

`BUCKYOS_HOST_GATEWAY` 在容器模式下是 `host.docker.internal`（指向宿主），原生模式下是 `127.0.0.1`。

### 端口和网络

应用只需要在 `0.0.0.0` 上监听 `BUCKYOS_SERVICE_PORT`，两种模式都适用：

- 容器模式下它是 `inner_port`（例如 3000），宿主把分配给实例的端口映射到这里。映射在宿主的所有地址上，所以能连到这个节点的设备可以用 `http://<节点地址>:<实例端口>/` 直接访问应用，不经过网关的登录检查。应用的接口如果不能公开，要自己校验调用者，或者用防火墙挡住这些端口（端口范围见[路径与端口](enterprise/paths-and-ports.md#应用的端口)）。
- 原生模式下它直接是分配给实例的端口。加载器通过 `127.0.0.1:<端口>` 检查应用是否就绪：启动 120 秒后仍没有在这个端口上接受连接，实例状态里会报 `not_listening` 错误。

网关把 `https://<子域名>.<Zone 域名>/` 的请求转发到这个端口。应用不需要自己处理 TLS 和证书。

准备好处理请求之后再开始监听。用户从桌面打开应用时，桌面会等这个端口应答 HTTP 请求（任何状态码都算）再进入应用，最多等 30 秒；登录服务、初始化数据库这类启动工作放在监听之前，不会让用户看到网关错误，但超过 30 秒还没监听，用户会看到“还没有启动完成”。

访问系统服务走本节点的 NodeGateway：`http://$BUCKYOS_HOST_GATEWAY:3180/kapi/<服务名>`。系统服务之间用 kRPC 协议，挂在 `/kapi/<service_name>` 下，过程见 [kRPC 端到端](../../doc/zh_CN/flow-krpc.md)。

### 目录

容器模式下的挂载：

| 容器内路径 | 宿主上的位置 | 读写 | 用途 |
| --- | --- | --- | --- |
| `/mnt/buckyos/pkg` | 已安装的包 | 只读 | 包的原始内容 |
| `/opt/buckyos/instance` | 每个实例一个 Docker 卷 `buckyos-instance-<实例键>` | 读写 | 工作副本、依赖缓存（Deno 缓存、Python 虚拟环境） |
| `BUCKYOS_DATA_DIR` 的值（`$BUCKYOS_ROOT/data/home/<owner>/.local/share/<app_id>`） | 同一路径 | 读写 | 持久数据 |
| `/opt/buckyos/logs` | `$BUCKYOS_ROOT/logs/apps/<实例键>` | 读写 | 应用自己的日志文件 |
| `/opt/buckyos/storage` | `$BUCKYOS_ROOT/storage/apps/<实例键>` | 读写 | 这个实例自己的存储目录 |
| `/opt/buckyos/etc` | `$BUCKYOS_ROOT/etc` | 只读 | 系统配置 |
| `/opt/buckyos/tools` | 扩展工具卷 | 只读 | ffmpeg、pandoc 等扩展工具，`bin/` 已加入 `PATH` |

每次启动时，入口脚本把 `/mnt/buckyos/pkg` 同步到实例卷里的工作副本（`/opt/buckyos/bin/<app_id>` 指向它），进程在工作副本里运行。

数据只往 `BUCKYOS_DATA_DIR` 里写：它在应用升级、重启后都保留。实例卷里的内容是缓存，可以被重建。`/opt/buckyos/storage` 是这个实例自己的存储目录，不是节点的 `storage/`，看不到节点上的 NamedStore 和别的实例；卸载时选择删除数据会把它一起删除。需要保存对象时使用系统服务（例如应用对象桶）。

节点开启了 SELinux 时（例如 Fedora、RHEL 默认的 Enforcing 模式），容器只能写入标签为 `container_file_t` 的文件。上表里读写的宿主目录由 Docker 在每次启动容器时打上这个标签（挂载选项 `z`），从备份恢复或从别处移进来的文件也会在下次启动时改过来。只读的挂载不改标签。

原生模式下没有挂载，进程直接看到节点上的这些目录，Deno 权限只放开：

- 网络（`--allow-net`）和环境变量（`--allow-env`）；
- 读：包目录，以及下面四个目录；
- 读写：数据目录（`BUCKYOS_DATA_DIR`）、缓存目录（`$BUCKYOS_ROOT/data/cache/<owner>/<app_id>`，Deno 缓存 `DENO_DIR` 在它下面）、日志目录（`$BUCKYOS_ROOT/logs/apps/<实例键>`）、存储目录（`BUCKYOS_STORAGE_DIR`，`$BUCKYOS_ROOT/storage/apps/<实例键>`）。

不能启动子进程，也看不到节点上的其他文件。预装的脚本应用使用产品清单里为它列出的权限。

“实例键”是应用实例标识 `<AppId>@<所有者>` 的 SHA-256 十六进制值，可以自己算出来：

```bash
printf '%s' 'hello-script.alice.bns.did@alice' | sha256sum
```

## 身份和调用系统服务

`BUCKYOS_APP_TOKEN` 是节点签发的一次性登录断言。使用支持自动交换断言的 TypeScript SDK 时，从 `buckyos/node` 导入 `buckyos`，依次调用 `await buckyos.initBuckyOS()` 和 `await buckyos.login()`。SDK 用断言向 verify-hub（统一登录服务）换取绑定到本实例的会话令牌和刷新令牌，之后自动续期。代码见[优先使用 TypeScript 的服务端示例](typescript-first.md#最小示例脚本应用的服务端)。

其他语言和旧版 SDK 可直接调用 `http://$BUCKYOS_HOST_GATEWAY:3180/kapi/verify-hub` 的 `login_by_jwt`，目标为 `{ "kind": "app", "app_instance_id": "<app_id>@<owner>" }`。已手动换取令牌的应用可以将它们传给 `initBuckyOS`，见 [BuckyOS Runtime](runtime.md#typescript应用服务)。

应用刚启动时，NodeGateway 或 verify-hub 可能还没有就绪。对连接失败和 502、503、504 要重试；401、403 和凭据被拒绝则应直接报错。sys_test 就是这样处理的。

应用以“应用实例”的身份调用系统服务，能做什么由系统授予这个实例的权限决定，不等于它的所有者能做什么。

## 按名打开受管数据库

声明了受管数据库的脚本应用登录后，可从 `buckyos/node` 调用 `buckyos.openRdb`。原生 Deno 和容器 Worker 都使用加载器注入的私有入口 `BUCKYOS_RDB_ENDPOINT`。节点根据本次启动的设备断言和 Verify Hub 会话识别调用方，每次操作复查授权与已安装规格。重启、撤权或更换部署后要重新登录、打开实例。旧节点或没有声明实例的启动环境缺少入口时，SDK 报 `rdb_unavailable`，不会在 `BUCKYOS_DATA_DIR` 另建库。

部署时请一并更新 Verify Hub 和 node-daemon。旧版 Verify Hub 签发的应用会话缺少启动代次绑定，节点会拒绝访问。原生入口只监听本机回环地址。Linux 上的容器入口只监听 Docker 默认网桥 `docker0` 的私有地址，网桥不可用时不会回退到公网监听。

在 `dapp_meta/app.json` 的 `service_config_tips.rdb_instances` 中按名声明实例。下面的 `games` 库保存请求号，按棋局和版本去重。

```json
{
  "games": {
    "backend": "sqlite",
    "version": 1,
    "partitions": ["user_data"],
    "schema": {
      "sqlite": "CREATE TABLE claims (game_id TEXT NOT NULL, revision BIGINT NOT NULL, request_id TEXT NOT NULL UNIQUE, PRIMARY KEY (game_id, revision))"
    }
  }
}
```

普通应用只可声明 `user_data` 和 `cache`，后者只放可重建的数据。只有一个分区时可以省略 `partition`。浏览器通过应用的业务接口访问数据。不要向浏览器暴露应用实例的令牌、数据库路径或任意 SQL 接口。

```ts
import { buckyos } from 'buckyos/node'

await buckyos.initBuckyOS()
await buckyos.login()
// 服务启动时打开，停止时调用 await db.close()
const db = await buckyos.openRdb('games', { partition: 'user_data' })

async function claim(gameId: string, revision: bigint, requestId: string) {
  return db.transaction(async tx => {
    const { rowsAffected } = await tx.execute(
      'INSERT INTO claims (game_id, revision, request_id) VALUES ($1, $2, $3) ' +
      'ON CONFLICT (game_id, revision) DO NOTHING',
      [gameId, revision, requestId],
    )
    const [row] = await tx.query(
      'SELECT request_id FROM claims WHERE game_id = $1 AND revision = $2',
      [gameId, revision],
    )
    return { acquired: rowsAffected === 1, requestId: row.request_id }
  })
}
```

每次传一条 SQL，值用 `$1`、`$2` 等占位符绑定。事务内只用回调收到的 `tx`，不要嵌套事务或在回调结束后复用 `tx`。回调或语句失败时 SDK 请求回滚。只有事务提交成功且 `acquired` 为真时才发送消息。遇到 `outcome_unknown` 时用新句柄按棋局和版本查证请求号，不要直接重放写入。

### 建库、升级与备份

- 应用提供建表 SQL 和从 1 开始的业务版本号。当前支持 SQLite，安装检查和打开实例时均拒绝 PostgreSQL（`unsupported_backend`）。全新空库在写锁内执行 `schema.sqlite`，和 `user_version` 一起提交。清单未提供 DDL 时可以传 `create: { sqlite: ddl }`。两者都缺时报 `schema_required`。已有库同版本重开不重建，版本未知或不匹配时报 `schema_mismatch`，原库保留。
- 未声明迁移的应用沿用首次建库和版本校验规则。仅调高 `version` 不会转换业务数据，已有私有 SQLite 也需要应用自行导入。
- 系统升级在副本上处理 SQLite 日志，不执行应用提供的 SQL。整机备份和恢复包含 `user_data`，不包含 `cache`。卸载选择保留时，同一用户重装同一应用可再次打开原库。选择删除会清理该应用实例的受管数据和缓存。

### 让脚本应用迁移受管 SQLite

单节点、单实例且自动启动的脚本应用可以在 `service_config_tips` 中增加 `rdb_upgrade`。使用配套的 CLI 和节点。源文件 `app.json` 仍用版本 1，打包工具为这类应用生成 AppDoc 2。旧节点会拒绝该包。普通程序更新保持库名、分区和格式版本不变，节点复用已有库。第一次把原库纳入管理时，节点从原来的 `connection` 读取数据。

例如把相册库从 1 升到 2。在 `rdb_instances.library` 中声明 SQLite、`version: 2`、`partitions: ["user_data"]` 和新版建表 SQL。以下是对应的 `rdb_upgrade`。发布前把示例摘要换成实际转换步骤的 SHA-256，换算法也要换摘要。平台将声明和包标识一起纳入确认指纹，应用负责执行这些步骤。

```json
{
  "mode": "offline",
  "resources": [{
    "name": "library", "partition": "user_data",
    "readable": [1], "target": 2,
    "steps": [{
      "from": 1, "to": 2, "id": "split-library",
      "digest": "sha256:17bfbec25f392a43ff82315d1d9e3cc7bab17f3ea9586552098d592699455105"
    }]
  }]
}
```

每个持久库都要列出。每个来源版本至多有一条出边，沿声明必须能到达目标。跳版可以声明连续步骤，只有最终目标有独立写库。旧库同名同格式也要按 `copyId` 区分。预检会拒绝缺失的依赖、未知格式、没有路径或空间不足的升级。额外空间按每个新目标至少 1 MiB、来源和日志大小的两倍估算，实际用量取决于应用的索引和写入量。

服务端登录后、监听端口或启动业务作业前，调用 `buckyos.prepareRdbUpgrade`。以下离线示例把业务转换和核对交给应用自己的 `convertAndVerify`。它必须支持空来源、同格式复用和中断续跑。

```ts
const ctx = await buckyos.prepareRdbUpgrade(async ctx => {
  if (ctx.status.phase !== 'preparing') return
  const target = await ctx.openTarget('library')
  try {
    const sources = await ctx.openSources('library')
    try {
      await convertAndVerify(sources, target)
    } finally {
      await Promise.all(sources.map(db => db.close()))
    }
    await ctx.releaseSources(sources.map(db => db.copyId))
  } finally {
    await target.close()
  }
}, async () => {
  await stopAcceptingRequestsAndCloseHandles()
})
const db = await buckyos.openRdb('library')
```

准备中只有显式打开的新目标可写。复用库的准备句柄为只读，提交后重新打开。回调成功返回时 SDK 自动请求就绪，也可以显式调用 `ctx.reportReady()`。离线模式必须先完成校验并解除全部来源依赖。准备失败可以调用 `ctx.fail(code)` 或抛出异常。停止回调有 3 秒宽限期，超时节点会撤权并排空在途操作。退出时可调用 `ctx.stopWatching()` 停止轮询。

能保证跨版去重、关联、分页和排序正确时才选 `progressive`。先在准备回调内核对新库和来源，返回后开放服务并启动补录。每次启动都用 `await buckyos.rdbUpgradeStatus()` 检查剩余来源和 `inheritedTask`。按目标、最近来源、更早来源的顺序查找，遇到删除标记即停止。编辑、新增和删除都只写目标，后台按主键条件插入，禁止覆盖编辑和删除标记。每批结果和游标放进同一个目标库事务。以游标恢复，`ctx.reportProgress({done, total})` 仅供展示。校验资产 ID、相册版本、成员顺序和失效引用后，先关闭来源句柄，再按标识逐份释放。无法保证查询正确时选离线模式。

切换前失败可以恢复旧部署。切换后可能已经有新写入，回退也要通过实库兼容性检查，必要时提供反向转换或由管理员明确恢复备份。停止、重启、备份和保留数据后重装均以生效记录和未释放依赖为准。节点在释放或放弃候选后至少保留一天，后续清理时再核对引用。应用私有文件、对象桶和外部挂载不随这套机制转换。可运行示例和打包方法见 `src/apps/sys_test/README.md`。

### 调用限制与验证

节点拒绝未声明的实例、多分区省略分区名、跨库访问、加载扩展、手写事务控制和 `PRAGMA`。使用有符号 64 位 `bigint` 保存大整数，SQLite 整数列读回为 `bigint`，BLOB 读回为 `Uint8Array`。每个应用实例最多同时持有 8 个句柄。节点最多同时持有 64 个物理连接。空闲 5 分钟后释放连接，下次使用句柄时重连。句柄数达上限时，新请求会淘汰最久未使用的空闲句柄，原调用方收到 `handle_closed` 后需重新打开。事务时限 30 秒，单次 SQL 最长 64 KiB，结果最多 4096 行、1 MiB。大查询请分页，网络请求放在提交后。

安装新版系统功能检测应用，调用 `POST /sdk/appservice/selftest/rdb`。每轮 `acquired` 应为 1。记录第一次的 `requestId`，重启或升级后再运行，检查 `created` 为 `false` 且请求号不变。

## 生命周期

- 启动：安装完成后，节点上的 node-daemon 在下一轮收敛中启动应用。node-daemon 周期性（约每 5 秒一轮）检查本机应运行的应用，已停止或已退出的会被重新启动。
- 容器模式：容器以 `--rm` 方式运行、不设 Docker 的重启策略，进程退出后容器随之删除，由 node-daemon 重新创建。
- 原生模式：进程如果在启动后 500 毫秒内退出，这次启动算失败，错误里带日志末尾几行。连续失败时，下一次尝试的间隔从 5 秒起翻倍，最长 300 秒。安装新版本、回滚、停止或重启应用后重新计数，不用等完这段时间。
- 每次启动前，加载器都会重新检查运行配置是否最新，以及产品版本是否仍然允许运行这个应用。
- 手动操作：`buckyos app stop <app>`、`buckyos app start <app>`、`buckyos app restart <app>`；`buckyos app status <app>` 看运行状态、子域名和可做的操作。`<app>` 写 AppId（如 `hello-script.alice.bns.did`）或 App DID，只写 `hello-script` 会被当成 `did:bns:hello-script` 而找不到。上一个操作还没完成时，新的操作会被拒绝（`APP_MUTATION_IN_PROGRESS`），等一会儿再试。
- 升级：安装更高版本的包（`buckyos --yes app install ./hello-script-0.2.0.pikg`）。升级会中断服务（`app status` 输出里 `upgrade_interrupts_service` 为 `true`），数据目录保留。版本只能往上走：同版本不同内容、更低版本都会被拒绝，回退到上一个版本用 `buckyos app rollback <app>`（先检查受管数据库是否兼容，数据不会自动回退）。
- 卸载：`buckyos --yes app uninstall <app> --data retain|delete`，`--data` 必须写。`delete` 删除数据目录、缓存目录、日志目录和实例卷；system-config 里的应用设置（`users/<owner>/apps/<app_id>/settings`）不会删除。命令默认最多等 30 秒（`--timeout` 可以改），报 `TIMEOUT` 时卸载仍在后台继续，用 `app status` 确认。

## 日志

`buckyos log` 只读系统服务的日志，看不到应用的日志。应用的日志在节点上：

- 容器模式：标准输出和标准错误进入容器日志，用 `docker logs buckyos-app-<子域名>` 查看（例如 `docker logs buckyos-app-buckyos-systest`）。应用自己写的日志文件放在 `BUCKYOS_LOG_DIR`（`/opt/buckyos/logs`），在宿主的 `$BUCKYOS_ROOT/logs/apps/<实例键>/` 下。
- 原生模式：标准输出和标准错误写到 `$BUCKYOS_ROOT/logs/apps/<实例键>/native.log`。进程启动时如果这个文件超过 16 MiB，旧内容轮转到 `native.log.1`。

## 从零到安装

下面的步骤在一台装了 `buckyos` CLI 和 Deno 的开发机上进行。开发环境的准备、CLI 怎么连上 Zone 见[搭建开发环境](dev-environment.md)。

### 1. 写入口

`dist/main.ts`：

```ts
const port = Number(Deno.env.get("BUCKYOS_SERVICE_PORT") ?? "3000");
Deno.serve({ hostname: "0.0.0.0", port }, (req) => {
  const url = new URL(req.url);
  return new Response(`hello from ${Deno.env.get("BUCKYOS_APP_ID") ?? "dev"}: ${url.pathname}\n`);
});
```

`dist/buckyos_script.json`：

```json
{ "entry": "main.ts" }
```

### 2. 本地运行

```bash
cd dist
deno check main.ts
BUCKYOS_SERVICE_PORT=38517 deno run --allow-net --allow-env main.ts
# 另一个终端
curl http://127.0.0.1:38517/abc      # → hello from dev: /abc
```

本地运行时没有 `BUCKYOS_APP_TOKEN` 等变量，代码要能在缺少它们时给出明确提示。

### 3. 生成元数据、打包

在项目根目录：

```bash
buckyos --non-interactive pikg init . --name hello-script --owner did:bns:alice --kind script --source ./dist
```

它生成 `dapp_meta/app.json` 和 `dapp_meta/pikg.json`。生成的 `service_config_tips` 是空的，按上文把 `www` 服务端点补进 `app.json`。然后：

```bash
buckyos pikg doctor dapp_meta      # 检查元数据和构建输出
buckyos pikg build dapp_meta       # 生成 dapp_dist/
buckyos pikg pack dapp_dist        # 打包并校验，得到 dapp_dist/hello-script-0.1.0.pikg
buckyos pikg info dapp_dist/hello-script-0.1.0.pikg
```

`pikg info` 里能看到 `app_type: "dapp"`，`pkg_list.script` 是 `all.script.hello-script.alice.bns.did#0.1.0`。这几条命令只在本地进行，不连接 Zone；如果 CLI 配了 `--profile`，执行它们时不要带。

`owner` 要换成你自己的 DID。在 Lite 版上，`owner` 必须是安装这个应用的用户。

### 4. 安装

第一次安装先生成安装计划，再按计划安装：

```bash
buckyos app fetch ./dapp_dist/hello-script-0.1.0.pikg --plan ./hello.install-plan.json
buckyos --yes app install ./dapp_dist/hello-script-0.1.0.pikg --plan ./hello.install-plan.json
buckyos app status hello-script.alice.bns.did
```

安装前命令会打印预检结果并要求确认，在脚本里执行时加 `--yes`。`app status` 显示 `READY` 后，用 `web_hosts` 里的子域名访问 `https://<子域名>.<Zone 域名>/`。

只有 Zone 管理员或管理员的读写模式 Agent 能安装应用。用私钥登录的管理员直接安装；用密码登录时，提交前再输一次密码。包的风险等级高时（例如未签名，或来自不认识的发布者），Agent 不能直接安装，需要管理员的密码。

### 5. 调试

- 看状态：`buckyos app status <app>`。
- 看日志：容器模式 `docker logs buckyos-app-<子域名>`，原生模式看 `native.log`。
- 改代码后：升版本号，重新打包，再 `buckyos --yes app install <新的 .pikg>` 升级。同一个版本号的内容变了会被拒绝。

`app install` 的 `--policy local-developer` 允许同版本覆盖，但只接受管理员用私钥登录的命令行会话（见[搭建开发环境](dev-environment.md)）；用密码登录或控制面板的 sudo 会话时，以 `POLICY_NOT_ALLOWED` 拒绝。没有私钥就升版本号。

一个更完整的参照是系统自带的 `buckyos-systest`（源码 `src/apps/sys_test/`）：它是脚本应用，用 SDK 以 AppService 身份登录，后台在 `/sdk/appservice/` 下提供接口，前端页面在 `web/` 里构建后随包提供。

## 对应实现

- `src/kernel/buckyos-api/src/app_upgrade.rs`、`src/kernel/buckyos-api/src/app_upgrade/`、`src/apps/sys_test/rdb_upgrade.ts` 和 `src/apps/sys_test/rdb_upgrade_package.ts` 负责托管副本、升级入口和示例。

- `src/kernel/node_daemon/src/app_loader.rs`：应用加载器，选择运行方式；容器模式的 Worker 容器（挂载、环境变量、端口映射），原生模式的 Deno 启动、环境变量和权限
- `src/kernel/node_daemon/src/native_app.rs`：原生进程的启动、停止、就绪检查、失败退避和日志轮转
- `src/kernel/node_daemon/src/run_item.rs`：node-daemon 收敛运行项（不存在则部署启动、停止则启动）
- `src/kernel/node_daemon/src/node_daemon.rs`：node-daemon 的收敛循环
- `publish/aios/entrypoint.sh`：Worker 镜像的入口：同步工作副本、识别语言、找入口、运行 Deno 或 Python
- `src/kernel/buckyos-api/src/product.rs`：产品版本、准入规则、`buckyos_script.json` 与入口候选、原生模式的入口解释器
- `src/kernel/buckyos-api/src/app_identity.rs`：AppId、AppInstanceId 和实例键（`runtime_key`）
- `src/kernel/buckyos-api/src/app_doc.rs`：AppDoc、`service_endpoints` 与 `expose` 的字段
- `src/kernel/buckyos-api/src/pikg_trust.rs`：包的风险等级、版本规则（升级、同版本、降级）
- `src/frame/control_panel/src/app_install_driver.rs`：安装时的校验（`appdoc_binding` 等）
- `src/product/full.json`、`src/product/lite.json`：两种产品版本的清单
- `src/kernel/scheduler/src/app.rs`：脚本应用的运行方式（容器或原生）
- `src/kernel/scheduler/src/install_plan_executor.rs`：安装时分配子域名
- `src/frame/control_panel/src/app_install_frontdoor.rs`：谁能安装、sudo 与 Agent 的限制、`--policy` 只接受管理员用私钥登录的命令行会话
- `src/apps/sys_test/`：内置的脚本应用示例（AppService 登录、打包、依赖随包）
- `test/app_installer_test/pikg_samples/script-host/`：最小的 Python 脚本应用样例
- `../buckyos-websdk/src/runtime.ts`：SDK 的 AppService 运行时（身份环境变量、服务地址、令牌校验）
- `../buckyos-websdk/src/node.ts`、`../buckyos-websdk/src/rdb_client.ts`：服务端的受管数据库客户端
- `src/kernel/node_daemon/src/app_rdb/`、`src/kernel/verify_hub/src/main.rs`：私有入口、会话校验与 SQLite 驱动
- `src/apps/sys_test/rdb_selftest.ts`：事务与重启读回示例
- `../buckyos-websdk/src/pikg/appdoc.ts`、`src/kernel/buckyos-api/src/rdb_mgr.rs`：应用清单和数据库分区校验
- `../buckyos-websdk/cli/modules/pikg.ts`：`buckyos pikg` 命令（`--kind script`）
- `../buckyos-websdk/cli/modules/app.ts`：`buckyos app` 命令（fetch、install、status、restart、rollback、uninstall 等）

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [Rust App Loader](../../design/app_service/rust_app_loader.md)
- [PIKG 包类型](../../design/pikg/types.md)
- [应用包配置](../../design/sdk/app-package-config.md)
- [应用开发快速上手](../../design/sdk/app-dev-quickstart.md)
