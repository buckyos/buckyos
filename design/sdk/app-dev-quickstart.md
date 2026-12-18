# 第三方应用开发：从 HTTP Server 到本地 DV 测试

相关命令规范、包类型、Agent/skill、构建与历史设计索引见 [PIKG 文档总览](../pikg/README.md)。

给开发者和 Coding Agent 的最短路径：**安装 SDK → 编写应用 → 打包 PIKG → 安装到 DV → 改代码、升版本、重新打包升级。** 适用于 Beta 2.2；应用包扩展名为 `.pikg`。

## 1. 在应用项目中安装 SDK

准备 Node.js ≥ 22.13、npm 和可用的 Docker。以下应用命令均在你自己的项目根目录执行。

```bash
npm install buckyos
npx buckyos --version
npx buckyos command describe pikg init
```

SDK 与 CLI 来自同一个 `buckyos` npm 包；提交项目 lockfile。已有 TypeScript 项目继续使用原来的框架、构建命令和目录结构。

## 2. 把 TypeScript HTTP Server 打包成 PIKG

照常编写 HTTP Server，用 Dockerfile 将 Node runtime、编译后的 JS 和运行依赖装进镜像。服务监听 `0.0.0.0:3000`，镜像启动命令直接运行服务。Docker 镜像的 Linux 架构须与 DV 节点匹配。

```bash
npm run build
docker build -t local/app1:0.1.0 .
npx buckyos pikg init . --name app1 --owner did:bns:devtest --kind docker --source local/app1:0.1.0 --version 0.1.0
```

`pikg init` 只生成打包元数据。将 `dapp_meta/app.json` 的 `service_config_tips` 设为下面的 HTTP 端点声明；端口须与 Server 一致：

```json
{
  "service_endpoints": {
    "www": {
      "protocol": "http",
      "inner_port": 3000,
      "required": true,
      "expose": { "route": { "type": "web" }, "scope": "", "allow_guest": false }
    }
  }
}
```

```bash
npx buckyos pikg build ./dapp_meta
npx buckyos pikg pack ./dapp_dist
npx buckyos pikg info ./dapp_dist/app1-0.1.0.pikg
```

提交 `dapp_meta/`；将 `dapp_dist/` 加入 `.gitignore`。SDK 工具消费已构建的镜像，不替应用执行 TypeScript 或 Docker 构建。`did:bns:devtest` 仅用于此本地测试示例，正式发行应使用自己的 Owner DID。

## 3. 从源码启动本地 BuckyOS DV

系统环境有两条路径：使用 nightly 系统安装包，并完成激活和测试配置；或从源码构建、直接生成预设的 DV 配置。**快速迭代阶段推荐源码 DV**。npm 的 `buckyos` 是 SDK/CLI，不是 BuckyOS 系统安装包。

以下为 macOS/Linux shell 示例；使用专门的开发机或 VM，不与正式运行的 BuckyOS 共用运行目录。先按仓库 [README](../../README.md#getting-started) 和 [devenv.py](../../devenv.py) 准备 Rust、Python 3.12、uv、Node/pnpm、Deno ≥ 2.2、Docker 等构建依赖。两个仓库放在同一父目录：

```bash
git clone --branch main https://github.com/buckyos/cyfs-gateway.git
git clone --branch main https://github.com/buckyos/buckyos.git
cd cyfs-gateway/src
uvx --from "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main" buckyos-build
uvx --from "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main" buckyos-install --app=cyfs-gateway
cd ../../buckyos/src
uv run buckyos-build.py
uv run start.py --all
uv run check.py
```

`buckyos-build.py` 先准备 SDK/Tool 分发包，再调用 devkit 的 `buckyos-build`：同级目录有 `buckyos-websdk` 时从源码构建（构建失败即中止），没有时使用 npm 发布的 `buckyos@latest`；只有使用预构建分发包时才需要同时提供四个 `BUCKYOS_SDK_TOOL_*`。直接运行 devkit 的 `buckyos-build` 会跳过 SDK/Tool 准备，而 `start.py` 要求 `rootfs/libexec/buckyos-tool/` 中已有分发包。

`--all` 使用 `dev` 配置：Zone 为 `test.buckyos.io`，Owner 为 `devtest`，无需手工激活。检查须显示已激活且核心服务可用。该域名及通配子域名用于回环测试，预期解析到 `127.0.0.1`；在开发机浏览器访问 `http://test.buckyos.io`。若在 VM 中运行，应在 VM 内访问，或另行配置宿主机解析和转发。

环境维护命令均在 `buckyos/src` 执行：

| 目的 | 命令 / 操作 |
| --- | --- |
| 只重启，不更新文件 | `uv run start.py --skip-update` |
| 用上一次构建结果更新系统并重启 | `uv run start.py` |
| 更新 BuckyOS 源码后的运行环境 | 停止环境，更新源码，重跑上面的发行物准备和构建，再执行 `uv run start.py` |
| 重新生成 DV 配置 | `uv run start.py --all`，会重建配置和运行状态，但保留 `data/home`、`data/srv`、`storage` 等持久数据 |
| 得到完全干净的 BuckyOS 数据环境 | `uv run stop.py` 后，将专用测试运行目录整体移到备份位置，再执行 `uv run start.py --all`；不是仅执行 `--all` |

运行目录默认为 `/opt/buckyos`，以 `BUCKYOS_ROOT` 和实际进程路径为准。彻底重建后应用需重新安装；Docker 镜像缓存不会因此清空。若进程由系统服务托管，先停止对应系统服务，避免自动拉起。

## 4. 把 PIKG 安装到 DV

回到应用项目，配置一个显式指向 DV 的 CLI profile。当前 CLI 的 `config set --profile-name` 不会新建 profile 文件（不存在时报 `readfile '…/profiles/dv.json'`），先建一个空 profile；Tool 配置目录默认是 `~/.buckyos_tool`（`BUCKYOS_TOOL_CONFIG_DIR` 可改）：

```bash
mkdir -p ~/.buckyos_tool/profiles
[ -f ~/.buckyos_tool/profiles/dv.json ] || echo '{"schema_version":1}' > ~/.buckyos_tool/profiles/dv.json
npx buckyos config set zone --value test.buckyos.io --profile-name dv
npx buckyos config set default_protocol --value http:// --profile-name dv
```

装包只有 Zone 管理员能做，改变安装状态的调用（提交、确认、卸载、上架）还要 sudo 会话。下面的 Node 片段用源码 `dev` 配置的预设管理员 `devtest` / `bucky2025` 向 verify-hub 申请一个 Control Panel 的 sudo 会话，保存到本机文件；将 `.dv-session-token` 加入 `.gitignore`。只用于本地 DV；sudo 会话约 10 分钟过期，过期或环境重建后重新执行。在终端里手工执行时不需要这段：直接输密码登录，安装提交时再确认一次，见[搭建开发环境](../../sdk/zh_CN/dev-environment.md)。

```bash
node --input-type=module <<'JS'
import { writeFileSync } from 'node:fs';
import { buckyos } from 'buckyos/node';
const nonce = Date.now();
const rpc = new buckyos.kRPCClient('http://test.buckyos.io/kapi/verify-hub', null, nonce);
const { session_token } = await rpc.call('sudo_by_password', {
  username: 'devtest', password: buckyos.hashPassword('devtest', 'bucky2025', nonce),
  target: { kind: 'system', service_id: 'control-panel' }, login_nonce: nonce,
});
if (!session_token) throw new Error('DV login failed');
writeFileSync('.dv-session-token', session_token, { mode: 0o600 });
JS
npx buckyos --profile dv --session-token-file ./.dv-session-token auth whoami
npx buckyos --profile dv --session-token-file ./.dv-session-token --non-interactive app fetch ./dapp_dist/app1-0.1.0.pikg --plan ./app1.install-plan.json
npx buckyos --profile dv --session-token-file ./.dv-session-token --non-interactive --yes --timeout 10m app install ./dapp_dist/app1-0.1.0.pikg --plan ./app1.install-plan.json
npx buckyos --profile dv --session-token-file ./.dv-session-token app status did:bns:app1.devtest
```

首次安装需要 `fetch` 生成的计划；若返回 `PLAN_INPUT_REQUIRED`，按命令 schema 用 `--input` 补齐目标和配置后重新生成。安装策略由包的安全等级决定（`design/pikg/types.md` §7）：未签名的开发包按“无签名（开发）”装，确认摘要里能看到安全等级和风险等级，不需要再传 `--policy`。

安装命令默认等待任务完成，但 CLI 默认超时只有 30 秒：Docker 应用安装通常更久，超时会以退出码 8 `TIMEOUT` 返回而任务继续执行，所以上面加了 `--timeout 10m`。`app status` 等命令按 App DID（`did:bns:<name>.<owner>`）或实例 ID（`app1.devtest.bns.did@devtest`）选择应用；只写 `app1` 会被解释成 `did:bns:app1` 而找不到。

正常情况下，Zone Owner 安装的 `app1` 可通过 **`http://app1.test.buckyos.io`** 访问；端点声明了 `allow_guest: false`，未登录会被重定向到登录页，先在浏览器登录 DV。实际域名以 `app status` 的 `web_hosts` 为准：命名冲突或其他用户安装可能带后缀，同一应用实例升级时保留分配。验证页面/API 确实来自当前版本。

## 5. 日常循环：改代码 → 打包新版本 → 升级

将 `dapp_meta/app.json.version` 改为 `0.1.1`；将 `pikg.json` 中镜像 source 改为 `local/app1:0.1.1`，`pikg_file` 同步改为 `app1-0.1.1.pikg`（`pikg init` 总会写入该字段）。保持 App DID 不变。重新 `pikg build` 会删除 `dapp_dist` 中上一版 PIKG，需要保留旧包时先复制出去。

```bash
npm run build
docker build -t local/app1:0.1.1 .
npx buckyos pikg build ./dapp_meta
npx buckyos pikg pack ./dapp_dist
npx buckyos pikg info ./dapp_dist/app1-0.1.1.pikg
npx buckyos --profile dv --session-token-file ./.dv-session-token --non-interactive --yes --timeout 10m app install ./dapp_dist/app1-0.1.1.pikg
npx buckyos --profile dv --session-token-file ./.dv-session-token app status did:bns:app1.devtest
```

**本地新包升级使用 `app install <新 PIKG>`，不带首次安装的 `--plan`。** 可先加 `--dry-run` 确认 `plan_use` 为 `UPGRADE`。`app upgrade` 经 BNS 解析 App DID 检查已发布版本，不接收本地 PIKG；本地开发包没有 BNS 记录，会返回 `TRUST_RESOLUTION_REQUIRED`。同一版本、同样内容的包返回已满足；同一版本、内容不同的包被拒（`CONFLICT`），每次测试新包都要递增版本号。（`--policy local-developer` 可以覆盖同一版本，但只接受管理员用私钥登录的 CLI 会话，这里的 Control Panel sudo 会话传了会返回 `POLICY_NOT_ALLOWED`。）升级保留当前安装设置和 `$BUCKYOS_DATA_DIR`（宿主机 `$BUCKYOS_ROOT/data/home/<owner>/.local/share/<app_id>/`）中的数据，可能短暂停机；完成后仍在同一子域名测试新版本和数据保留情况。

只改应用无需重新构建或重置 BuckyOS。任务等待超时可用 `npx buckyos --profile dv --session-token-file ./.dv-session-token --timeout 10m task wait <task-id>` 续等；系统异常先跑 `uv run check.py`，日志在 `$BUCKYOS_ROOT/logs`。

## 给 Coding Agent 的参考入口

以当前源码和 `npx buckyos command describe <module> <verb>` 为准；不要使用旧 AppDoc 示例替代 `dapp_meta` schema。

- [PIKG Docker 样例](../../test/app_installer_test/pikg_samples/docker/)：复用目录和端点声明，业务 Server/Dockerfile 留在应用项目。
- [PIKG 样例说明](../../test/app_installer_test/pikg_samples/README.md) 与 [安装测试](../../test/app_installer_test/README.md)：打包、安装和验收参考。
- [SDK/CLI 源码](https://github.com/buckyos/buckyos-websdk)：`cli/modules/pikg.ts`、`app.ts`、`cli/core/auth.ts`；Server 接入系统能力参考 `examples/app_service_local_debug.ts`。
- [System Notify](../message_hub/System%20Notify.md)：应用给自己的用户发通知、提问并等待回答（msg-center `notify.*`；Rust `MsgCenterClient::notify_*` 与 `runtime.wait_notify / answer_notify`，TS `MsgCenterClient.notifySend…`、`waitNotify`、`answerNotify`）。
- [start.py](../../src/start.py)、[DV 配置](../../src/devenv_config.ts)、[安装目录规则](../../src/bucky_project.yaml)、[CI 构建](../../.github/workflows/build-macos.yml)：系统启动、重建和构建的事实来源。
